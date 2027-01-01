//! Reopen intermediate signing and settlement points on the independently reviewed path.
//! Endpoint snapshots are already checked during collection. Never infer
//! that the archive extends back beyond the original protected checkpoint.
use super::*;

pub(super) fn check_opened_row(
    block: Hash64,
    daa: u64,
    prior: &v2::LockRow,
    lock: &v2::LockRow,
    receipt: v2::Payment,
) -> io::Result<()> {
    // Native payout fold stamps the accepting block and its DAA on the
    // exact pending row. A later paid snapshot alone cannot place that
    // transition here, even when two successive DAAs are equal.
    if block == receipt.block {
        if block == receipt.prefix.block
            || block == lock.block
            || daa != receipt.daa
            || daa <= lock.daa
            || *prior != (v2::LockRow { paid: Some(receipt), ..*lock })
        {
            return Err(invalid("reviewed acceptance disagrees with the recorded payout or its clock"));
        }
        return Ok(());
    }
    if block != receipt.prefix.block || lock.block == block || lock.daa >= daa || daa > receipt.daa {
        return Err(invalid("reviewed payout prefix does not follow the lock or precede payment"));
    }
    if prior.paid.is_some() || !preserved(prior, lock) {
        return Err(invalid("signed recovery prefix changed or already settled its pending lock"));
    }
    Ok(())
}

// The native fold first stamps the reservation as unpaid. Its actual
// accepting state must agree even if a later receipt already exists.
pub(super) fn check_reservation(block: Hash64, daa: u64, prior: &v2::LockRow, lock: &v2::LockRow) -> io::Result<()> {
    if block != lock.block || daa != lock.daa || *prior != (v2::LockRow { paid: None, ..*lock }) {
        return Err(invalid("payout differs from its original reservation or clock"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub(super) enum OpeningRow<'a> {
    Reservation(&'a v2::LockRow),
    Settlement(&'a v2::LockRow, &'a v2::Payment),
}

pub(super) type Requests<'a> = BTreeMap<Hash64, OpeningRow<'a>>;

pub(super) fn check_opening(
    expected: Hash64,
    requests: &Requests<'_>,
    block: Hash64,
    root: Hash64,
    daa: u64,
    mut read: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
) -> io::Result<()> {
    if expected != block {
        return Err(invalid("payment replay returned another history point"));
    }
    for (&id, &request) in requests {
        let prior = read(id)?.ok_or_else(|| invalid("intermediate state has no matching payout row"))?;
        match request {
            OpeningRow::Reservation(lock) => check_reservation(block, daa, &prior, lock)?,
            OpeningRow::Settlement(lock, receipt) => {
                if receipt.prefix.block == block && receipt.prefix.root != root {
                    return Err(invalid("payment signature disagrees with the selected intermediate state"));
                }
                check_opened_row(block, daa, &prior, lock, *receipt)?;
            }
        }
    }
    Ok(())
}

// V1 has its own request namespace and no payout receipt. A V2
// observation at the same block cannot stand in for the accepting lock.
type Locks<'a> = BTreeMap<Hash64, &'a v1::LockRow>;

pub(super) fn check_lock_at(row: &v1::LockRow, block: Hash64, daa: u64, original: Option<v1::LockRow>) -> io::Result<()> {
    if row.block != block || row.daa != daa || original.as_ref() != Some(row) {
        return Err(invalid("reviewed V1 obligation differs from its original acceptance"));
    }
    Ok(())
}

fn check_locks_at(
    locks: &Locks<'_>,
    block: Hash64,
    daa: u64,
    mut read: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
) -> io::Result<()> {
    for (&id, &row) in locks {
        check_lock_at(row, block, daa, read(id)?)?;
    }
    Ok(())
}

// When one reviewed payment funds another, the fee change must already
// exist at the consumer's signed prefix, not just at final acceptance.
// This only indexes known receipts. Other inputs still require native
// carrier and UTXO replay, never a guessed origin from a transaction ID.
#[derive(Default)]
pub(in crate::model::stores::gc2_bootstrap::trust) struct FeeChanges(BTreeMap<Hash64, FeeOrigin>);

struct FeeOrigin {
    id: Hash64,
    funding: SelectedFunding,
    payment: v2::Payment,
}

impl FeeChanges {
    pub(super) fn origin_block(&self, fee_tx: Hash64) -> Option<Hash64> {
        self.0.get(&fee_tx).map(|origin| origin.payment.block)
    }

    fn check(
        &self,
        receipt: &v2::Payment,
        daa: u64,
        mut read: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
    ) -> io::Result<()> {
        let Some(origin) = self.0.get(&receipt.fee_tx) else { return Ok(()) };
        if receipt.fee_index != 1 || origin.payment.daa >= daa || origin.payment.block == receipt.prefix.block {
            return Err(invalid("recovered fee change does not predate the signed payment prefix"));
        }
        let row = read(origin.id)?.ok_or_else(|| invalid("signed payout prefix omits the fee change origin"))?;
        if row.request.id()? != origin.id || row.paid != Some(origin.payment) || SelectedFunding::from(&row) != origin.funding {
            return Err(invalid("signed payout prefix changed the original fee payment"));
        }
        Ok(())
    }

    pub(super) fn check_group(
        &self,
        block: Hash64,
        daa: u64,
        requests: &Requests<'_>,
        mut read: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
    ) -> io::Result<()> {
        if !self.0.is_empty() {
            for request in requests.values() {
                if let OpeningRow::Settlement(_, receipt) = request
                    && receipt.prefix.block == block
                {
                    self.check(receipt, daa, &mut read)?;
                }
            }
        }
        Ok(())
    }
}

impl Settlements<'_> {
    // Resolve dependencies after collecting every generation. Only paid
    // escrow carriers can supply fee change. The full funding check also
    // excludes other carrier roles and duplicate outpoints.
    pub(in super::super) fn fee_changes(&self) -> io::Result<FeeChanges> {
        let wanted: BTreeSet<_> =
            self.receipts.values().filter_map(|(m, _)| self.spent.payment_intent(m.fee_tx).map(|_| m.fee_tx)).collect();
        let mut changes = FeeChanges::default();
        if wanted.is_empty() {
            return Ok(changes);
        }
        for (&id, &(receipt, _)) in &self.receipts {
            if wanted.contains(&receipt.tx) {
                let funding = *self.funding.get(&id).ok_or_else(|| invalid("missing selected reservation for fee change"))?;
                changes.0.insert(receipt.tx, FeeOrigin { id, funding, payment: receipt });
            }
        }
        for (receipt, _) in self.receipts.values() {
            if let Some(point) = self.snapshots.get(&receipt.prefix.block) {
                changes.check(receipt, point.daa, |id| point.payout(id).copied().map(Some))?;
            }
        }
        Ok(changes)
    }
}

impl<'a> Settlements<'a> {
    pub(in super::super) fn bind_replay(
        &mut self,
        reviewed: ReviewedPoints<'a>,
        prior_root: Hash64,
        edges: &'a [Edge<'a>],
    ) -> io::Result<()> {
        self.bind(reviewed, prior_root)?;
        // Only reservations after the corrected anchor can detach. Keep
        // their request IDs, never their former branch as a live mandate.
        // Both inventories are in the same verified primary-key order.
        let [_, anchor, export] = reviewed.snapshots;
        let mut fixed = anchor.locks.iter().peekable();
        for lock in export.locks {
            if fixed.next_if(|prior| *prior == lock).is_none() {
                self.legacy_suffix.insert(lock.request.id()?);
            }
        }
        if fixed.next().is_some() {
            return Err(invalid("reviewed export omitted a protected V1 obligation"));
        }
        self.replayed.try_reserve(1).map_err(|error| io::Error::new(io::ErrorKind::OutOfMemory, error))?;
        self.replayed.push(edges);
        Ok(())
    }

    // Ordinary issuer updates can separate two approvals whose exports
    // still overlap. They need not share a manifest digest. In particular
    // the overlapping suffix can be detached from today's selection and
    // never enter either native edge walk. Compare the retained originals
    // before using this combined history to reopen any payment points.
    fn check_shared_edges(&self) -> io::Result<()> {
        if self.replayed.iter().filter(|path| !path.is_empty()).take(2).count() < 2 {
            return Ok(());
        }
        // Retain the terminal snapshot of each path alongside the edge.
        // Compare different exports even when no selected reader can
        // reopen their common block. Identical export tips already share
        // the exact full snapshot checked in bind().
        let count = self
            .replayed
            .iter()
            .try_fold(0usize, |n, path| n.checked_add(path.len()))
            .ok_or_else(|| invalid("recovery edge inventory overflow"))?;
        let mut edges: Vec<(&Edge<'_>, &Hash64)> = Vec::new();
        edges.try_reserve_exact(count).map_err(|error| io::Error::new(io::ErrorKind::OutOfMemory, error))?;
        for path in &self.replayed {
            if let Some(end) = path.last() {
                edges.extend(path.iter().map(|edge| (edge, &end.block)));
            }
        }
        edges.sort_unstable_by(|(a, left), (b, right)| a.block.cmp(&b.block).then_with(|| left.cmp(right)));
        let mut shared = BTreeSet::new();
        for pair in edges.windows(2) {
            let [(a, left), (b, right)] = [pair[0], pair[1]];
            if a.block != b.block {
                continue;
            }
            if a != b {
                return Err(invalid("retained recovery histories disagree on the same payment block"));
            }
            if left != right {
                shared.extend([*left, *right]);
            }
        }
        // Keep just one occurrence per endpoint. Scan each participating
        // inventory once. Store changes only for nonempty shared blocks.
        edges.dedup_by(|a, b| a.0.block == b.0.block && a.1 == b.1);
        let mut seen = BTreeMap::<Hash64, (usize, recompute::Changes<'_>)>::new();
        for end in shared {
            let point = self.snapshots.get(&end).ok_or_else(|| invalid("missing reviewed payment export"))?;
            let rows = External { locks: point.locks, payouts: point.rows };
            let events = recompute::Changes::at_blocks(rows, |block| {
                let at = edges.binary_search_by(|(edge, tip)| edge.block.cmp(&block).then_with(|| (*tip).cmp(&end))).ok()?;
                let shared =
                    (at > 0 && edges[at - 1].0.block == block) || edges.get(at + 1).is_some_and(|(edge, _)| edge.block == block);
                shared.then_some(block)
            });
            for (block, current) in events {
                if let Some((count, previous)) = seen.get_mut(&block) {
                    if !current.agrees(previous) {
                        return Err(invalid("retained recovery histories disagree on shared reservations or settlements"));
                    }
                    *count += 1;
                } else {
                    seen.insert(block, (1, current));
                }
            }
        }
        // A missing batch is a statement of absence. A later settlement
        // cannot be projected back onto its reservation's accepting block.
        for group in edges.chunk_by(|a, b| a.0.block == b.0.block) {
            if seen.get(&group[0].0.block).is_some_and(|(count, _)| *count != group.len()) {
                return Err(invalid("retained recovery history omits a shared reservation or settlement"));
            }
        }
        // Different children can have different coinbases. The ordered
        // drain, including an empty drain, is fixed by their common parent.
        edges.dedup_by_key(|(edge, _)| edge.block);
        edges.sort_unstable_by_key(|(edge, _)| edge.parent);
        if edges.windows(2).any(|pair| pair[0].0.parent == pair[1].0.parent && pair[0].0.drain != pair[1].0.drain) {
            return Err(invalid("retained recovery histories disagree on a shared parent's payment drain"));
        }
        Ok(())
    }

    // Ordinary updates can separate two recoveries. A reservation present
    // at some, but not all, selected predecessor pins was accepted after
    // the first pin, even if neither paid projection contains its edge.
    // Count each accepting block once per pin. Never use a potentially
    // displaced export as evidence that a prior reservation was absent.
    fn between_reviews<I: Iterator<Item = Hash64>>(&self, blocks: impl Fn(Snapshot<'a>) -> I) -> io::Result<BTreeSet<Hash64>> {
        if self.prior_roots.len() < 2 {
            return Ok(BTreeSet::new());
        }
        let mut counts = BTreeMap::<Hash64, usize>::new();
        for predecessor in self.prior_roots.keys() {
            let point = self.snapshots.get(predecessor).ok_or_else(|| invalid("missing reviewed predecessor obligations"))?;
            for block in blocks(*point).collect::<BTreeSet<_>>() {
                *counts.entry(block).or_default() += 1;
            }
        }
        Ok(counts.into_iter().filter_map(|(block, count)| (count < self.prior_roots.len()).then_some(block)).collect())
    }

    // A later payment of a formerly pending row can refer to another
    // generation's intermediate point. Group across all archives before
    // reading the first point, and never include orphaned reservations.
    #[cfg(test)]
    fn plan<'b>(
        &'b self,
        inherited: &'b [Inherited<'b>],
        ancestor: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<BTreeMap<Hash64, Requests<'b>>> {
        self.plan_with_changes(inherited, &self.fee_changes()?, ancestor)
    }

    fn plan_with_changes<'b>(
        &'b self,
        inherited: &'b [Inherited<'b>],
        changes: &FeeChanges,
        mut ancestor: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<BTreeMap<Hash64, Requests<'b>>> {
        let mut wanted: BTreeSet<_> = self
            .receipts
            .values()
            .flat_map(|(receipt, _)| [receipt.prefix.block, receipt.block])
            .filter(|block| !self.snapshots.contains_key(block))
            .collect();
        // The paid projection still identifies the original reservation.
        // On a displaced export only paid rows and locks on the common
        // prefix survive. Replacements are checked separately below.
        let retained = || {
            inherited.iter().flat_map(|origin| {
                let (rows, selected) = match origin {
                    Inherited::Selected(rows, _) => (rows, None),
                    Inherited::Displaced { rows, selected, .. } => (rows, Some(selected)),
                };
                rows.payouts.iter().filter(move |row| row.paid.is_some() || selected.is_none_or(|set| set.contains(&row.block)))
            })
        };
        let introduced = self.between_reviews(|point| point.rows.iter().map(|row| row.block))?;
        let mut groups = BTreeMap::<_, Requests<'b>>::new();
        let mut reservations = BTreeSet::new();
        for row in retained() {
            if let Some(point) = self.snapshots.get(&row.block) {
                check_reservation(point.block, point.daa, point.payout(row.request.id()?)?, row)?;
            } else if introduced.contains(&row.block) {
                wanted.remove(&row.block);
                groups.entry(row.block).or_default();
            } else {
                reservations.insert(row.block);
            }
            // A reservation can already be paid at its first appearance
            // in a later archive. No earlier pending row would have put
            // this settlement in self.later. A later receipt may also
            // have been signed before the first snapshot of this lock.
            if introduced.contains(&row.block)
                && let Some((receipt, _)) = self.receipts.get(&row.request.id()?)
            {
                for block in [receipt.prefix.block, receipt.block] {
                    if wanted.remove(&block) {
                        groups.entry(block).or_default();
                    }
                }
            }
        }
        for path in &self.replayed {
            if wanted.is_empty() && reservations.is_empty() {
                break;
            }
            for edge in *path {
                let reservation = reservations.remove(&edge.block);
                if wanted.remove(&edge.block) || reservation {
                    groups.entry(edge.block).or_default();
                }
            }
        }
        // An obligation still pending at the last shared point can
        // settle beyond every archived export. Reopen the actual payment
        // block even if it is not an edge of any reviewed generation.
        for &(_, event) in &self.later {
            if wanted.remove(&event) {
                groups.entry(event).or_default();
            }
        }
        // A reaccepted reservation follows the common cut. Its signature
        // must follow that new reservation, even when the old export
        // contains no edge for the new branch.
        for (&id, lock) in &self.reaccepted {
            // Reviewed endpoints were checked during collection. For
            // intermediate reservations, also reopen unpaid requests.
            if !self.snapshots.contains_key(&lock.block) {
                wanted.remove(&lock.block);
                groups.entry(lock.block).or_default();
            }
            let Some((receipt, _)) = self.receipts.get(&id) else { continue };
            if wanted.remove(&receipt.prefix.block) {
                groups.entry(receipt.prefix.block).or_default();
            }
        }
        // A retained fee origin is also a lower bound on the signing
        // point. This can cover a gap between ordinary issuer updates
        // even when the principal reservation predates the first pin.
        if !wanted.is_empty() && !changes.0.is_empty() {
            for (receipt, _) in self.receipts.values() {
                if let Some(origin) = changes.origin_block(receipt.fee_tx)
                    && (groups.contains_key(&origin) || self.snapshots.contains_key(&origin))
                    && wanted.remove(&receipt.prefix.block)
                {
                    groups.entry(receipt.prefix.block).or_default();
                }
            }
        }
        // A signature can predate the retained history. For an unknown
        // point, only extend the read when it follows a selected unpaid
        // observation of that same request. An orphaned export cannot
        // establish that lower bound. Coalesce identical history walks.
        if !wanted.is_empty() && !self.later.is_empty() {
            let mut checked = BTreeSet::new();
            for origin in inherited {
                let (rows, through, selected) = match origin {
                    Inherited::Selected(rows, through) => (rows, *through, None),
                    Inherited::Displaced { rows, through, selected } => (rows, *through, Some(selected)),
                };
                for row in rows.payouts {
                    if row.paid.is_some() || selected.is_some_and(|set| !set.contains(&row.block)) {
                        continue;
                    }
                    let Some((receipt, _)) = self.receipts.get(&row.request.id()?) else { continue };
                    let signed = receipt.prefix.block;
                    if wanted.contains(&signed)
                        && checked.insert((through, signed))
                        && (through == signed || ancestor(through, signed)?)
                    {
                        groups.entry(signed).or_default();
                        wanted.remove(&signed);
                    }
                }
            }
        }
        if groups.is_empty() {
            return Ok(groups);
        }
        // Discover every selected point before attaching any rows. In
        // particular, an acceptance between two reviews can also sign or
        // settle a different request. Later discoveries must not clear
        // the first reservation. A matching ID alone never extends the
        // read window backwards past the first protected point.
        for row in retained().chain(self.reaccepted.values()) {
            let id = row.request.id()?;
            if let Some(group) = groups.get_mut(&row.block) {
                group.insert(id, OpeningRow::Reservation(row));
            }
            if let Some((receipt, _)) = self.receipts.get(&id) {
                for block in [receipt.prefix.block, receipt.block] {
                    if let Some(group) = groups.get_mut(&block) {
                        group.insert(id, OpeningRow::Settlement(row, receipt));
                    }
                }
            }
        }
        if self.receipts.iter().any(|(id, (receipt, _))| {
            [receipt.prefix.block, receipt.block].iter().any(|block| groups.get(block).is_some_and(|group| !group.contains_key(id)))
        }) {
            return Err(invalid("missing original reservation for intermediate signed payment"));
        }
        Ok(groups)
    }

    fn retained_locks<'b>(&'b self, inherited: &'b [Inherited<'b>]) -> io::Result<BTreeMap<Hash64, Locks<'b>>> {
        self.check_legacy_scope(&self.legacy_suffix)?;
        let mut wanted = BTreeMap::<Hash64, Locks<'b>>::new();
        for origin in inherited {
            let (rows, selected) = match origin {
                Inherited::Selected(rows, _) => (rows, None),
                Inherited::Displaced { rows, selected, .. } => (rows, Some(selected)),
            };
            for row in rows.locks.iter().filter(|row| selected.is_none_or(|set| set.contains(&row.block))) {
                let group = wanted.entry(row.block).or_default();
                if *group.entry(row.request.id()?).or_insert(row) != row {
                    return Err(invalid("different V1 originals for the same recovered obligation"));
                }
            }
        }
        if wanted.is_empty() && self.reaccepted_v1.is_empty() {
            return Ok(wanted);
        }
        // Endpoints have already been opened. Older locks outside the
        // retained history must not cause a lookup before the first pin.
        for (block, point) in &self.snapshots {
            if let Some(locks) = wanted.remove(block) {
                check_locks_at(&locks, *block, point.daa, |id| point.lock(id).copied().map(Some))?;
            }
        }
        let mut groups = BTreeMap::new();
        for edge in self.replayed.iter().flat_map(|path| path.iter()) {
            if wanted.is_empty() {
                break;
            }
            if let Some(locks) = wanted.remove(&edge.block) {
                groups.insert(edge.block, locks);
            }
        }
        if !wanted.is_empty() {
            for block in self.between_reviews(|point| point.locks.iter().map(|row| row.block))? {
                if let Some(locks) = wanted.remove(&block) {
                    groups.insert(block, locks);
                }
            }
        }
        // A replacement can be on a new branch outside every old
        // export. Its accepting point is mandatory even in that case.
        for (&id, row) in &self.reaccepted_v1 {
            if let Some(point) = self.snapshots.get(&row.block) {
                check_lock_at(row, point.block, point.daa, Some(*point.lock(id)?))?;
            } else if *groups.entry(row.block).or_default().entry(id).or_insert(row) != row {
                return Err(invalid("inconsistent V1 acceptance in retained and replacement history"));
            }
        }
        Ok(groups)
    }

    // Run outside the selected-tip visitor. A route retry must open a new
    // reader and must not keep the result of a partially completed visit.
    pub(in super::super) fn open_payment_points<'b>(
        &'b self,
        owner: &Guard,
        reader: Reader<'_>,
        cut: Publication,
        inherited: &'b [Inherited<'b>],
    ) -> io::Result<BTreeMap<Hash64, (Hash64, u64)>> {
        let mut verified = BTreeMap::new();
        if self.receipts.is_empty() && self.reaccepted.is_empty() && self.reaccepted_v1.is_empty() && self.replayed.is_empty() {
            return Ok(verified);
        }
        owner.reviewing(Progress::PhysicalPayments);
        self.check_shared_edges()?;
        owner.reviewing(Progress::ProtectedPayments);
        let locks = self.retained_locks(inherited)?;
        let changes = self.fee_changes()?;
        let mut groups = self.plan_with_changes(inherited, &changes, |a, b| reader.ancestor(a, b))?;
        for &block in locks.keys() {
            groups.entry(block).or_default();
        }
        for (block, requests) in groups {
            owner.reviewing(
                if requests.values().any(|request| matches!(request, OpeningRow::Settlement(_, receipt) if receipt.block == block)) {
                    Progress::AcceptedPayments
                } else {
                    Progress::ProtectedPayments
                },
            );
            let opened = reader.read_route(|native| {
                let mut visited = false;
                let mut complete = None;
                native.palw_tb1_read_schedule_state(cut.tip, block, &mut |state| {
                    complete = None;
                    if std::mem::replace(&mut visited, true) {
                        return Err(invalid("duplicate payment history point during recovery"));
                    }
                    let point = state.last_point().ok_or_else(|| invalid("missing payment position"))?;
                    let root = state.state_root();
                    check_opening(block, &requests, point.block, root, point.daa_score, |id| state.external_payout_lock(id))?;
                    changes.check_group(block, point.daa_score, &requests, |id| state.external_payout_lock(id))?;
                    if let Some(expected) = locks.get(&block) {
                        check_locks_at(expected, point.block, point.daa_score, |id| state.external_lock(id))?;
                    }
                    complete = Some((root, point.daa_score));
                    Ok(())
                })?;
                complete.ok_or_else(|| super::super::super::unavailable("protected payment history unavailable"))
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
    fn retained_v1_locks_require_the_exact_selected_acceptance_and_skip_orphaned_and_older_rows() {
        let h = Hash64::from_u64_word;
        let first = legacy_fixture(payout_fixture().0);
        let another = |nonce, block| v1::LockRow { request: v1::Request { nonce, ..first.request }, block, ..first };
        let second = another(2, first.block);
        let detached = another(3, h(70));
        let older = another(4, h(71));
        let rows = [first, second, detached, older];
        let origins = [Inherited::Displaced {
            rows: External { locks: &rows, payouts: &[] },
            selected: BTreeSet::from([first.block, older.block]),
            through: first.block,
        }];
        let edges = [
            Edge { parent: h(73), block: first.block, coinbase: h(74), drain: &[] },
            Edge { parent: first.block, block: detached.block, coinbase: h(75), drain: &[] },
        ];
        let mut ledger = Settlements::default();
        ledger.replayed.extend([&edges[..], &edges[..]]);
        let plan = ledger.retained_locks(&origins).unwrap();
        assert_eq!(plan.len(), 1);
        let group = &plan[&first.block];
        assert_eq!(group.len(), 2);
        let id = first.request.id().unwrap();
        let check = |observed, daa| check_locks_at(group, first.block, daa, |key| Ok(if key == id { observed } else { Some(second) }));
        check(Some(first), first.daa).unwrap();
        assert!(check(Some(first), first.daa + 1).is_err());
        assert!(check(None, first.daa).is_err());
        let changed = v1::LockRow { intent_tx: h(76), ..first };
        assert!(check(Some(changed), first.daa).is_err());
        assert!(check(Some(v1::LockRow { source_tx: h(77), ..first }), first.daa).is_err());

        // An already opened endpoint is checked locally and not read again.
        let mut current = [first, second];
        current.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        ledger.snapshots.insert(first.block, Snapshot { block: first.block, daa: first.daa, locks: &current, rows: &[] });
        assert!(ledger.retained_locks(&origins).unwrap().is_empty());
        ledger.snapshots.get_mut(&first.block).unwrap().daa += 1;
        assert!(ledger.retained_locks(&origins).is_err());
        ledger.snapshots.get_mut(&first.block).unwrap().daa = first.daa;
        ledger.snapshots.get_mut(&first.block).unwrap().locks = &[];
        assert!(ledger.retained_locks(&origins).is_err());
    }

    #[test]
    fn cold_recovery_opens_a_reaccepted_v1_obligation_on_the_replacement_branch_only() {
        let h = Hash64::from_u64_word;
        let original = legacy_fixture(payout_fixture().0);
        let id = original.request.id().unwrap();
        let through = h(61);
        let tip = h(62);
        let current = v1::LockRow { block: h(63), intent_tx: h(64), ..original };
        let rows = [original];
        let origins = [Inherited::Displaced { rows: External { locks: &rows, payouts: &[] }, selected: BTreeSet::new(), through }];
        let cold = |new| {
            let mut ledger = Settlements::default();
            ledger.legacy_suffix.insert(id);
            origins[0].inspect(|_| Ok(new), |_| panic!(), &mut ledger)?;
            Ok::<_, io::Error>(ledger)
        };
        assert!(cold(None).unwrap().retained_locks(&origins).unwrap().is_empty());
        assert!(cold(Some(original)).is_err());
        let ledger = cold(Some(current)).unwrap();
        let groups = ledger.retained_locks(&origins).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[&current.block][&id], &current);
        for edge in [(through, current.block), (current.block, tip)] {
            assert!(cold(Some(current)).unwrap().confirm(tip, |a, b| Ok((a, b) != edge)).is_err());
        }
        cold(Some(current)).unwrap().confirm(tip, |_, _| Ok(true)).unwrap();
    }

    #[test]
    fn reaccepted_payout_after_a_detached_export_opens_only_the_new_lock_and_its_actual_receipt() {
        let h = Hash64::from_u64_word;
        let (archived, receipt) = payout_fixture();
        let id = archived.request.id().unwrap();
        let replacement = v2::LockRow { block: h(80), intent_tx: h(81), fee: archived.fee + 1, ..archived };
        let paid = v2::LockRow { paid: Some(receipt), ..replacement };
        let through = h(82);
        let tip = h(83);
        let rows = [archived];
        let origins = [Inherited::Displaced { rows: External { locks: &[], payouts: &rows }, selected: BTreeSet::new(), through }];
        let collect = |row| {
            let mut ledger = Settlements::default();
            ledger.roots.insert(h(87), h(88));
            ledger.snapshots.insert(h(87), Snapshot { block: h(87), daa: 14, locks: &[], rows: &rows });
            origins[0].inspect(
                |_| panic!(),
                |observed| {
                    assert_eq!(observed, id);
                    Ok(row)
                },
                &mut ledger,
            )?;
            Ok::<_, io::Error>(ledger)
        };
        collect(None).unwrap().confirm(tip, |_, _| panic!()).unwrap();
        assert!(collect(Some(archived)).is_err());
        let pending = collect(Some(replacement)).unwrap();
        assert!(pending.receipts.is_empty());
        pending.confirm(tip, |a, b| Ok([(through, replacement.block), (replacement.block, tip)].contains(&(a, b)))).unwrap();
        let open = collect(Some(paid)).unwrap();
        let plan = open.plan(&origins, |_, _| panic!()).unwrap();
        assert_eq!(plan.len(), 3);
        let prefix = receipt.prefix;
        let check =
            |row| check_opening(prefix.block, &plan[&prefix.block], prefix.block, prefix.root, replacement.daa + 1, |_| Ok(Some(row)));
        check(replacement).unwrap();
        assert!(check(archived).is_err());
        assert!(check(paid).is_err());
        check_opening(receipt.block, &plan[&receipt.block], receipt.block, h(85), receipt.daa, |_| Ok(Some(paid))).unwrap();
        for edge in [
            (through, replacement.block),
            (replacement.block, tip),
            (replacement.block, prefix.block),
            (prefix.block, receipt.block),
            (receipt.block, tip),
        ] {
            assert!(collect(Some(paid)).unwrap().confirm(tip, |a, b| Ok((a, b) != edge)).is_err());
        }

        let verified = collect(Some(paid)).unwrap().reopened(tip, BTreeMap::new(), |_, _| Ok(true)).unwrap();
        assert!(verified.pending.contains(&id));
        assert_eq!(verified.later.get(&id), Some(&(receipt, replacement.daa)));
        verified.check(&collect(Some(paid)).unwrap(), tip, |_, _| panic!()).unwrap();
        assert!(verified.check(&collect(None).unwrap(), tip, |_, _| Ok(true)).is_err());
        verified.check(&collect(None).unwrap(), tip, |_, _| Ok(false)).unwrap();
    }

    #[test]
    fn unpaid_reacceptance_uses_the_exact_reviewed_reservation_or_reopens_its_native_block() {
        let h = Hash64::from_u64_word;
        let (archived, receipt) = payout_fixture();
        let lock = v2::LockRow { block: h(80), intent_tx: h(81), fee: archived.fee + 1, ..archived };
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let rows = [archived];
        let origins =
            [Inherited::Displaced { rows: External { locks: &[], payouts: &rows }, selected: BTreeSet::new(), through: h(82) }];
        let collect = |ledger: &mut Settlements<'_>| origins[0].inspect(|_| panic!(), |_| Ok(Some(lock)), ledger);
        let mut opened = Settlements::default();
        collect(&mut opened).unwrap();
        let groups = opened.plan(&origins, |_, _| panic!()).unwrap();
        assert_eq!(groups.len(), 1);
        let read = |row| check_opening(lock.block, &groups[&lock.block], lock.block, h(83), lock.daa, |_| Ok(row));
        read(Some(lock)).unwrap();
        assert!(read(None).is_err());
        assert!(read(Some(paid)).is_err());
        for (observed, daa, valid) in [
            (Some(lock), lock.daa, true),
            (Some(lock), lock.daa + 1, false),
            (Some(archived), lock.daa, false),
            (Some(paid), lock.daa, false),
            (None, lock.daa, false),
        ] {
            let mut history = Settlements::default();
            history.snapshots.insert(lock.block, Snapshot { block: lock.block, daa, locks: &[], rows: observed.as_slice() });
            assert_eq!(collect(&mut history).is_ok(), valid);
            if valid {
                assert!(history.plan(&origins, |_, _| panic!()).unwrap().is_empty());
            }
        }
    }

    #[test]
    fn detached_payment_edges_across_ordinary_updates_must_agree_before_reopening() {
        struct NoHistory;
        impl ConsensusApi for NoHistory {}
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let owner = local(temp.path());
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(10), generation: 3, import_epoch: 4 };
        let queue = [(h(31), PalwPayoutV2 { payload: h(32), amount: 19 })];
        let first = Edge { parent: h(1), block: h(2), coinbase: h(21), drain: &[] };
        let shared = Edge { parent: first.block, block: h(3), coinbase: h(22), drain: &queue };
        let tail = Edge { parent: shared.block, block: h(4), coinbase: h(23), drain: &[] };
        let retired = [first, shared, tail];
        let unrelated = [Edge { parent: h(8), block: h(9), coinbase: h(24), drain: &[] }];
        let sibling = Edge { parent: shared.parent, block: h(5), coinbase: h(25), drain: &queue };
        let check_paths = |other: &[Edge<'_>], valid| {
            // Each release is internally continuous. Their original paths
            // can start at different positions and arrive in either order.
            check(other[0].parent, other.last().unwrap().block, other, |_| Ok(())).unwrap();
            for order in [[&retired[..], &unrelated, other], [other, &unrelated, &retired[..]]] {
                let mut ledger = Settlements::default();
                ledger.replayed.extend(order);
                let observed = ledger.open_payment_points(&owner, Reader::Online(&NoHistory), cut, &[]);
                if valid {
                    assert!(observed.unwrap().is_empty());
                } else {
                    assert_eq!(observed.unwrap_err().kind(), io::ErrorKind::InvalidData);
                    assert_eq!(*owner.review_progress.lock().unwrap(), Progress::PhysicalPayments);
                }
            }
        };
        check_paths(&[shared, tail], true);
        check_paths(&[sibling], true);
        check_paths(&[Edge { coinbase: h(26), ..shared }, tail], false);
        check_paths(&[Edge { parent: h(7), ..shared }, tail], false);
        check_paths(&[Edge { drain: &[], ..sibling }], false);
        let changed = [(queue[0].0, PalwPayoutV2 { amount: 18, ..queue[0].1 })];
        check_paths(&[Edge { drain: &changed, ..sibling }], false);
    }

    #[test]
    fn overlapping_exports_replay_the_same_reservations_and_receipts_at_each_shared_block() {
        struct NoHistory;
        impl ConsensusApi for NoHistory {}
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let owner = local(temp.path());
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(80), generation: 5, import_epoch: 4 };
        let (lock, receipt) = payout_fixture();
        let legacy = legacy_fixture(lock);
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let edge = |parent, block| Edge { parent, block, coinbase: h(28), drain: &[] };
        let before = edge(h(1), h(2));
        let shared = edge(before.block, lock.block);
        let signed = edge(lock.block, receipt.prefix.block);
        let settled = edge(signed.block, receipt.block);
        let earlier = [before, shared, edge(lock.block, h(24))];
        let later = [shared, signed, settled, edge(settled.block, h(25))];
        let paid_branch = [before, shared, signed, settled, edge(settled.block, h(26))];
        let pending = External { locks: &[legacy], payouts: &[lock] };
        let complete = External { locks: &[legacy], payouts: &[paid] };
        let check = |first: &[Edge<'_>], left: External<'_>, right: External<'_>, valid| {
            for order in [[(first, left), (&later[..], right)], [(&later[..], right), (first, left)]] {
                let mut ledger = Settlements::default();
                for (path, rows) in order {
                    let prior = Snapshot { block: path[0].parent, daa: 10, locks: &[], rows: &[] };
                    let export = Snapshot { block: path.last().unwrap().block, daa: 16, locks: rows.locks, rows: rows.payouts };
                    let roots = ReviewedRoots {
                        anchor: v2::Prefix { block: prior.block, root: h(50) },
                        export: v2::Prefix { block: export.block, root: h(51) },
                    };
                    let points = ReviewedPoints { roots, snapshots: [prior, prior, export] };
                    ledger.bind_replay(points, roots.anchor.root, path).unwrap();
                }
                let result = ledger.open_payment_points(&owner, Reader::Online(&NoHistory), cut, &[]);
                if valid {
                    assert!(result.unwrap().is_empty());
                } else {
                    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
                    assert_eq!(*owner.review_progress.lock().unwrap(), Progress::PhysicalPayments);
                }
            }
        };
        // Only the lock is common, so a payment on the longer suffix is valid.
        check(&earlier, pending, complete, true);
        check(&earlier, pending, External { locks: &[], ..complete }, false);
        check(&earlier, pending, External { payouts: &[], ..complete }, false);
        check(&earlier, pending, External { locks: &[v1::LockRow { intent_tx: h(60), ..legacy }], ..complete }, false);
        check(&earlier, pending, External { payouts: &[v2::LockRow { fee: lock.fee + 1, ..paid }], ..complete }, false);
        check(&earlier, External { locks: &[], payouts: &[] }, complete, false);
        // Both paths now contain the accepting edge. Its receipt must agree.
        check(&paid_branch, complete, complete, true);
        check(&paid_branch, pending, complete, false);
        let changed = v2::LockRow { paid: Some(v2::Payment { fee_index: receipt.fee_index + 1, ..receipt }), ..lock };
        check(&paid_branch, complete, External { payouts: &[changed], ..complete }, false);
    }

    #[test]
    fn signed_fee_change_requires_the_selected_original_reservation_at_the_reviewed_cut() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let later = v2::LockRow {
            request: v2::Request { nonce: 2, source: h(71), ..lock.request },
            source_tx: h(72),
            fee_tx: h(73),
            intent_tx: h(74),
            ..lock
        };
        let payment = v2::Payment {
            tx: h(75),
            fee_tx: receipt.tx,
            fee_index: 1,
            block: h(76),
            daa: 18,
            prefix: v2::Prefix { block: h(77), root: h(78) },
            ..receipt
        };
        // The archived consumer can still be pending. Its selected payment
        // must reopen exactly the producer from the selected inventory.
        let history = [paid, later];
        let selected = Inherited::Selected(External { locks: &[], payouts: &history }, payment.prefix.block);
        let check = |origin| {
            let mut rows = [origin, later];
            rows.sort_by_key(|row| row.request.id().unwrap().as_bytes());
            let mut ledger = Settlements::default();
            let pin = Snapshot { block: payment.prefix.block, daa: 17, rows: &rows, locks: &[] };
            ledger.snapshots.insert(pin.block, pin);
            selected.inspect(
                |_| panic!(),
                |id| Ok(Some(if id == lock.request.id()? { paid } else { v2::LockRow { paid: Some(payment), ..later } })),
                &mut ledger,
            )?;
            ledger.fee_changes().map(drop)
        };
        for changed in [
            v2::LockRow { block: h(80), ..paid },
            v2::LockRow { daa: lock.daa - 1, ..paid },
            v2::LockRow { fee: lock.fee + 1, ..paid },
            v2::LockRow { fee_tx: h(81), ..paid },
            v2::LockRow { fee_index: 0, ..paid },
        ] {
            assert_eq!(check(changed).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        check(paid).unwrap();
    }

    #[test]
    fn signed_payout_reopens_the_fee_change_origin_before_using_an_older_pending_reservation() {
        let h = Hash64::from_u64_word;
        let (first, receipt) = payout_fixture();
        let paid = v2::LockRow { paid: Some(receipt), ..first };
        let second = v2::LockRow {
            request: v2::Request { nonce: 2, source: h(71), ..first.request },
            source_tx: h(72),
            fee_tx: h(73),
            intent_tx: h(74),
            ..first
        };
        let later = v2::Payment {
            tx: h(75),
            fee_tx: receipt.tx,
            fee_index: 1,
            block: h(76),
            daa: 18,
            prefix: v2::Prefix { block: h(77), root: h(78) },
            ..receipt
        };
        let id = first.request.id().unwrap();
        let next_id = second.request.id().unwrap();
        let settled = v2::LockRow { paid: Some(later), ..second };
        let mut source = [paid, second];
        source.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let rows = [paid, settled];
        let origins = [Inherited::Selected(External { locks: &[], payouts: &rows }, h(79))];
        for order in [[paid, settled], [settled, paid]] {
            let mut ledger = Settlements::default();
            for row in order {
                ledger.check_paid(&[row], |_| Ok(Some(row))).unwrap();
            }
            // Both principal locks predate the first pin. The retained
            // fee payment alone places the signature after that pin.
            let pin = Snapshot { block: receipt.block, daa: receipt.daa, rows: &source, locks: &[] };
            ledger.snapshots.insert(pin.block, pin);
            let fees = ledger.fee_changes().unwrap();
            let plan = ledger.plan_with_changes(&origins, &fees, |_, _| panic!()).unwrap();
            let signed = later.prefix.block;
            let group = &plan[&signed];
            assert!(group.contains_key(&next_id));
            let check = |daa, row| {
                fees.check_group(signed, daa, group, |key| {
                    assert_eq!(key, id);
                    Ok(row)
                })
            };
            assert!(check(receipt.daa, Some(paid)).is_err());
            assert!(check(receipt.daa + 1, None).is_err());
            assert!(check(receipt.daa + 1, Some(first)).is_err());
            assert!(check(receipt.daa + 1, Some(v2::LockRow { intent_tx: h(80), ..paid })).is_err());
            assert!(check(receipt.daa + 1, Some(v2::LockRow { paid: Some(v2::Payment { fee: 2, ..receipt }), ..paid })).is_err());
            let pending = fees.check_group(signed, receipt.daa + 1, group, |_| Err(io::ErrorKind::WouldBlock.into()));
            assert_eq!(pending.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            check(receipt.daa + 1, Some(paid)).unwrap();
            // A retained endpoint uses its original inventory, even
            // when no intermediate reader would be opened for it.
            ledger.snapshots.insert(signed, Snapshot { block: signed, daa: receipt.daa + 1, rows: &[], ..pin });
            assert!(ledger.fee_changes().is_err());
            ledger.snapshots.insert(signed, Snapshot { block: signed, daa: receipt.daa + 1, ..pin });
            ledger.fee_changes().unwrap();
        }
    }

    #[test]
    fn ordinary_updates_between_recoveries_reopen_new_reservations_signatures_and_payments() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let pending = v2::LockRow { request: v2::Request { nonce: 2, source: h(61), ..lock.request }, intent_tx: h(181), ..lock };
        let earlier = v2::LockRow { request: v2::Request { nonce: 3, source: h(62), ..lock.request }, block: h(63), daa: 9, ..lock };
        let legacy = legacy_fixture(lock);
        let prior =
            v1::LockRow { request: v1::Request { nonce: 2, ..legacy.request }, block: earlier.block, daa: earlier.daa, ..legacy };
        let first = Snapshot { block: h(70), daa: 10, locks: &[prior], rows: &[earlier] };
        let mut rows = [paid, pending, earlier];
        let mut locks = [legacy, prior];
        rows.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        locks.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let last = Snapshot { block: h(71), daa: 16, locks: &locks, rows: &rows };
        let origins =
            [first, last].map(|point| Inherited::Selected(External { locks: point.locks, payouts: point.rows }, point.block));
        let id = lock.request.id().unwrap();
        // Two reservations in the same block count once per predecessor.
        // Neither export has a payment edge in the ordinary update interval.
        for order in [[first, last], [last, first]] {
            let mut ledger = Settlements::default();
            for point in order {
                let prefix = v2::Prefix { block: point.block, root: h(point.daa + 100) };
                let reviewed = ReviewedPoints { roots: ReviewedRoots { anchor: prefix, export: prefix }, snapshots: [point; 3] };
                ledger.bind_replay(reviewed, prefix.root, &[]).unwrap();
            }
            for origin in &origins {
                origin
                    .inspect(
                        |key| Ok(locks.iter().copied().find(|row| row.request.id().unwrap() == key)),
                        |key| Ok(rows.iter().copied().find(|row| row.request.id().unwrap() == key)),
                        &mut ledger,
                    )
                    .unwrap();
            }
            assert!(ledger.later.is_empty());
            let legacy_points = ledger.retained_locks(&origins).unwrap();
            assert_eq!(legacy_points.len(), 1);
            assert_eq!(legacy_points[&legacy.block][&legacy.request.id().unwrap()], &legacy);
            let points = ledger.plan(&origins, |_, _| panic!()).unwrap();
            assert_eq!(points.len(), 3);
            assert_eq!(points[&lock.block].len(), 2);
            let check = |block, root, daa, row| {
                check_opening(block, &points[&block], block, root, daa, |key| Ok(if key == id { row } else { Some(pending) }))
            };
            check(lock.block, h(72), lock.daa, Some(lock)).unwrap();
            check(receipt.prefix.block, receipt.prefix.root, 14, Some(lock)).unwrap();
            check(receipt.block, h(73), receipt.daa, Some(paid)).unwrap();
            assert!(check(lock.block, h(72), lock.daa, Some(paid)).is_err());
            assert!(check(receipt.prefix.block, h(74), 14, Some(lock)).is_err());
            assert!(check(receipt.block, h(73), receipt.daa, None).is_err());

            // Signed in the same interval, but only paid after the
            // second protected snapshot. No older archive edge exists.
            let later = v2::Payment {
                tx: h(75),
                fee_tx: h(76),
                block: h(77),
                daa: 17,
                prefix: v2::Prefix { block: h(78), root: h(79) },
                ..receipt
            };
            let request = pending.request.id().unwrap();
            ledger.record(last.block, request, &pending, later).unwrap();
            let points = ledger.plan(&origins, |_, _| panic!()).unwrap();
            for block in [later.prefix.block, later.block] {
                assert!(points[&block].contains_key(&request));
            }
        }
    }

    #[test]
    fn pending_reservations_between_reviews_survive_a_shared_signature_or_payment_opening() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let new = |nonce, block, daa| v2::LockRow {
            request: v2::Request { nonce, source: h(50 + nonce), ..lock.request },
            source_tx: h(60 + nonce),
            intent_tx: h(70 + nonce),
            fee_tx: h(80 + nonce),
            block,
            daa,
            ..lock
        };
        let signed = new(2, receipt.prefix.block, lock.daa + 1);
        let accepted = new(3, receipt.block, receipt.daa);
        let mut rows = [paid, signed, accepted];
        rows.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let first = Snapshot { block: h(90), daa: lock.daa, locks: &[], rows: &[lock] };
        let last = Snapshot { block: h(91), daa: receipt.daa + 1, locks: &[], rows: &rows };
        let id = lock.request.id().unwrap();
        for order in [[first, last], [last, first]] {
            let mut ledger = Settlements::default();
            let origins = order.map(|point| {
                let prefix = v2::Prefix { block: point.block, root: h(100 + point.daa) };
                let reviewed = ReviewedPoints { roots: ReviewedRoots { anchor: prefix, export: prefix }, snapshots: [point; 3] };
                ledger.bind_replay(reviewed, prefix.root, &[]).unwrap();
                Inherited::Selected(External { locks: &[], payouts: point.rows }, point.block)
            });
            for origin in &origins {
                origin
                    .inspect(|_| panic!(), |key| Ok(rows.iter().copied().find(|row| row.request.id().unwrap() == key)), &mut ledger)
                    .unwrap();
            }
            // Both original blocks are already required by their new
            // reservations. No extra route lookup or duplicate read.
            let plan = ledger.plan(&origins, |_, _| panic!()).unwrap();
            assert_eq!(plan.len(), 2);
            for (pending, original, root) in [(signed, lock, receipt.prefix.root), (accepted, paid, h(92))] {
                let group = &plan[&pending.block];
                assert_eq!(group.len(), 2);
                let inspect = |a, b| {
                    check_opening(pending.block, group, pending.block, root, pending.daa, |key| Ok(if key == id { a } else { b }))
                };
                inspect(Some(original), Some(pending)).unwrap();
                assert!(inspect(None, Some(pending)).is_err());
                assert!(inspect(Some(original), None).is_err());
                assert!(inspect(Some(original), Some(v2::LockRow { fee: pending.fee + 1, ..pending })).is_err());
            }
        }
    }

    #[test]
    fn reviewed_reservations_reopen_the_original_unpaid_state_only_on_retained_edges() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let pending = v2::LockRow { request: v2::Request { nonce: 2, source: h(61), ..lock.request }, ..lock };
        let detached = v2::LockRow { block: h(62), intent_tx: h(63), ..pending };
        let earlier = v2::LockRow { request: v2::Request { nonce: 3, source: h(64), ..lock.request }, block: h(65), ..lock };
        let rows = [paid, pending, earlier];
        let rejected = [detached];
        let origins = [
            Inherited::Selected(External { locks: &[], payouts: &rows }, h(66)),
            Inherited::Displaced { rows: External { locks: &[], payouts: &rejected }, selected: BTreeSet::new(), through: h(67) },
        ];
        let edges = [
            Edge { parent: h(67), block: lock.block, coinbase: h(68), drain: &[] },
            Edge { parent: h(67), block: detached.block, coinbase: h(69), drain: &[] },
        ];
        let mut history = Settlements::default();
        history.replayed.extend([&edges[..1], &edges[1..]]);
        let id = lock.request.id().unwrap();
        history.observe(id, &paid, receipt).unwrap();
        let plan = history.plan(&origins, |_, _| panic!()).unwrap();
        assert_eq!(plan.len(), 1);
        let requests = &plan[&lock.block];
        assert_eq!(requests.len(), 2);
        let read = |row, daa| {
            check_opening(lock.block, requests, lock.block, h(70), daa, |key| {
                if key == id {
                    Ok(row)
                } else {
                    assert_eq!(key, pending.request.id()?);
                    Ok(Some(pending))
                }
            })
        };
        read(Some(lock), lock.daa).unwrap();
        assert!(read(Some(lock), lock.daa + 1).is_err());
        for wrong in [None, Some(paid), Some(v2::LockRow { intent_tx: h(71), ..lock })] {
            assert!(read(wrong, lock.daa).is_err());
        }

        let single = [paid];
        let original = [lock];
        let origins = [Inherited::Selected(External { locks: &[], payouts: &single }, h(66))];
        history.snapshots.insert(lock.block, Snapshot { block: lock.block, daa: lock.daa, locks: &[], rows: &original });
        assert!(history.plan(&origins, |_, _| panic!()).unwrap().is_empty());
        history.snapshots.get_mut(&lock.block).unwrap().daa += 1;
        assert!(history.plan(&origins, |_, _| panic!()).is_err());
    }

    #[test]
    fn intermediate_signed_point_reopens_one_exact_pending_lock_per_payment_across_generations() {
        let h = Hash64::from_u64_word;
        let (one, receipt) = payout_fixture();
        let two = v2::LockRow { request: v2::Request { nonce: 2, source: h(43), ..one.request }, intent_tx: h(181), ..one };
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
        let groups = ledger.plan(&origins, |_, _| panic!()).unwrap();
        assert_eq!(groups.len(), 3);
        // Both rows were created in the same block. The newer snapshot of
        // the first row must still reopen its original, unpaid reservation.
        let locks = &groups[&one.block];
        assert_eq!(locks.len(), 2);
        assert!(matches!(locks[&a], OpeningRow::Reservation(row) if *row == one));
        assert!(matches!(locks[&b], OpeningRow::Reservation(row) if *row == two));
        let verify = |pending| {
            check_opening(one.block, locks, one.block, h(52), one.daa, |id| {
                Ok(if id == a { Some(one) } else { pending })
            })
        };
        verify(Some(two)).unwrap();
        for invalid in [None, Some(one), Some(second)] {
            assert!(verify(invalid).is_err());
        }
        // The second payment was made after its reviewed pending point.
        // Both requests share the same accepting block.
        let accepted = &groups[&receipt.block];
        assert_eq!(accepted.len(), 2);
        let settle = |row| {
            check_opening(receipt.block, accepted, receipt.block, h(51), receipt.daa, |id| {
                Ok(Some(if id == a { first } else { row }))
            })
        };
        settle(second).unwrap();
        assert!(settle(two).is_err());
        assert!(settle(first).is_err());
        let prefix = receipt.prefix;
        let requests = &groups[&prefix.block];
        assert_eq!(requests.len(), 2);
        assert!(ledger.plan(&origins[..1], |_, _| panic!()).is_err());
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
    fn a_post_export_settlement_reopens_its_acceptance_and_only_the_retained_signed_point() {
        let h = Hash64::from_u64_word;
        let (first, receipt) = payout_fixture();
        let second = v2::LockRow { request: v2::Request { nonce: 2, source: h(71), ..first.request }, intent_tx: h(181), ..first };
        let later = v2::Payment { tx: h(72), fee_tx: h(73), ..receipt };
        let rows = [first, second];
        let external = External { locks: &[], payouts: &rows };
        let through = h(74);
        let origins = [
            Inherited::Selected(external, through),
            Inherited::Displaced { rows: external, selected: BTreeSet::new(), through: h(75) },
        ];
        let a = first.request.id().unwrap();
        let b = second.request.id().unwrap();
        let paid = v2::LockRow { paid: Some(receipt), ..first };
        let other = v2::LockRow { paid: Some(later), ..second };
        let mut ledger = Settlements::default();
        origins[0].inspect(|_| panic!(), |id| Ok(Some(if id == a { paid } else { other })), &mut ledger).unwrap();
        assert!(ledger.replayed.is_empty());
        for covered in [false, true] {
            let mut reads = 0;
            let groups = ledger
                .plan(&origins, |base, signed| {
                    reads += 1;
                    assert_eq!((base, signed), (through, receipt.prefix.block));
                    Ok(covered)
                })
                .unwrap();
            assert_eq!(reads, 1);
            assert_eq!(groups.contains_key(&receipt.prefix.block), covered);
            let accepted = &groups[&receipt.block];
            assert_eq!(accepted.len(), 2);
            assert!(accepted.contains_key(&b));
            let inspect = |row| {
                check_opening(receipt.block, accepted, receipt.block, h(76), receipt.daa, |id| {
                    Ok(if id == a { row } else { Some(other) })
                })
            };
            inspect(Some(paid)).unwrap();
            assert!(inspect(Some(first)).is_err());
            assert!(inspect(None).is_err());
            assert!(inspect(Some(v2::LockRow { paid: Some(later), ..first })).is_err());
        }
        let failed = ledger.plan(&origins, |_, _| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(ledger.plan(&origins, |_, _| Ok(true)).unwrap().len(), 2);
    }

    #[test]
    fn recovered_acceptance_requires_the_exact_paid_row_and_daa_at_a_reviewed_endpoint() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let id = lock.request.id().unwrap();
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let replacement = v2::LockRow { paid: Some(v2::Payment { tx: h(61), ..receipt }), ..lock };
        let rows = [lock];
        let origin = Inherited::Selected(External { locks: &[], payouts: &rows }, h(62));
        for (observed, daa, valid) in [
            (Some(paid), receipt.daa, true),
            (Some(paid), receipt.daa + 1, false),
            (Some(lock), receipt.daa, false),
            (Some(replacement), receipt.daa, false),
            (Some(v2::LockRow { fee: lock.fee + 1, ..paid }), receipt.daa, false),
            (None, receipt.daa, false),
        ] {
            let mut ledger = Settlements::default();
            ledger.snapshots.insert(receipt.block, Snapshot { block: receipt.block, daa, locks: &[], rows: observed.as_slice() });
            let result = origin.inspect(
                |_| panic!(),
                |key| {
                    assert_eq!(key, id);
                    Ok(Some(paid))
                },
                &mut ledger,
            );
            assert_eq!(result.is_ok(), valid);
        }
    }

    #[test]
    fn one_intermediate_opening_checks_a_settlement_and_another_requests_signed_prefix() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let other = v2::LockRow { request: v2::Request { nonce: 2, source: h(60), ..lock.request }, intent_tx: h(181), ..lock };
        let next = v2::Payment {
            prefix: v2::Prefix { block: receipt.block, root: h(61) },
            block: h(62),
            tx: h(63),
            fee_tx: h(64),
            ..receipt
        };
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let rows = [paid, other];
        let origins = [Inherited::Selected(External { locks: &[], payouts: &rows }, h(65))];
        let edge = [Edge { parent: receipt.prefix.block, block: receipt.block, coinbase: h(66), drain: &[] }];
        let mut ledger = Settlements::default();
        ledger.replayed.push(&edge);
        let first = lock.request.id().unwrap();
        ledger.observe(first, &paid, receipt).unwrap();
        ledger.observe(other.request.id().unwrap(), &other, next).unwrap();
        let groups = ledger.plan(&origins, |_, _| panic!()).unwrap();
        assert_eq!(groups.len(), 1);
        let requests = &groups[&receipt.block];
        assert_eq!(requests.len(), 2);
        let check = |root, daa, observed| {
            check_opening(receipt.block, requests, receipt.block, root, daa, |id| Ok(if id == first { observed } else { Some(other) }))
        };
        check(next.prefix.root, receipt.daa, Some(paid)).unwrap();
        assert!(check(receipt.prefix.root, receipt.daa, Some(paid)).is_err());
        assert!(check(next.prefix.root, receipt.daa - 1, Some(paid)).is_err());
        assert!(check(next.prefix.root, receipt.daa, Some(lock)).is_err());
        assert!(check(next.prefix.root, receipt.daa, None).is_err());
        assert!(check(next.prefix.root, receipt.daa, Some(v2::LockRow { paid: Some(next), ..lock })).is_err());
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
        assert!(ledger.plan(&origins, |_, _| panic!()).unwrap().is_empty());
        ledger.replayed.push(&edge);
        let cut = Publication { tip: h(35), generation: 2, import_epoch: 3 };
        let native = Absent { tip: cut.tip, expected: receipt.prefix.block };
        let error = ledger.open_payment_points(&owner, Reader::Online(&native), cut, &origins).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*owner.review_progress.lock().unwrap(), Progress::ProtectedPayments);
        ledger
            .snapshots
            .insert(receipt.prefix.block, Snapshot { block: receipt.prefix.block, daa: receipt.daa, locks: &[], rows: &rows });
        assert!(ledger.plan(&origins, |_, _| panic!()).unwrap().is_empty());
        let accepted = [Edge { parent: receipt.prefix.block, block: receipt.block, coinbase: h(36), drain: &[] }];
        ledger.replayed.push(&accepted);
        let native = Absent { tip: cut.tip, expected: receipt.block };
        let error = ledger.open_payment_points(&owner, Reader::Online(&native), cut, &origins).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*owner.review_progress.lock().unwrap(), Progress::AcceptedPayments);

        // A settled request beyond the original export must use the
        // same retryable reader even with no archived edge at acceptance.
        ledger.replayed.clear();
        ledger.record(h(33), lock.request.id().unwrap(), &lock, receipt).unwrap();
        let error = ledger.open_payment_points(&owner, Reader::Online(&native), cut, &origins).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*owner.review_progress.lock().unwrap(), Progress::AcceptedPayments);

        // An approved pending lock on a retained edge needs its original
        // accepting state even when no receipt has ever been issued.
        let reservation = [Edge { parent: h(36), block: lock.block, coinbase: h(38), drain: &[] }];
        let mut unpaid = Settlements::default();
        unpaid.replayed.push(&reservation);
        let native = Absent { tip: cut.tip, expected: lock.block };
        let error = unpaid.open_payment_points(&owner, Reader::Online(&native), cut, &origins).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*owner.review_progress.lock().unwrap(), Progress::ProtectedPayments);

        // A V1 lock has no V2 payout row. Its original accepting
        // block is still required when it falls on a replayed edge.
        let legacy = [legacy_fixture(lock)];
        let only_v1 = [Inherited::Selected(External { locks: &legacy, payouts: &[] }, h(33))];
        let error = unpaid.open_payment_points(&owner, Reader::Online(&native), cut, &only_v1).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*owner.review_progress.lock().unwrap(), Progress::ProtectedPayments);

        // A reaccepted request can still be unpaid. An unavailable
        // reservation block must hold the same cold review for retry.
        let mut pending = Settlements::default();
        let replacement = v2::LockRow { block: h(37), ..lock };
        let displaced =
            [Inherited::Displaced { rows: External { locks: &[], payouts: &rows }, selected: BTreeSet::new(), through: h(33) }];
        displaced[0].inspect(|_| panic!(), |_| Ok(Some(replacement)), &mut pending).unwrap();
        let native = Absent { tip: cut.tip, expected: replacement.block };
        let error = pending.open_payment_points(&owner, Reader::Online(&native), cut, &displaced).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*owner.review_progress.lock().unwrap(), Progress::ProtectedPayments);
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
        existing.roots.insert(h(41), h(47));
        existing.snapshots.insert(h(41), Snapshot { block: h(41), daa: payment.daa, locks: &[], rows: &paid });
        let retained = existing.reopened(h(42), BTreeMap::new(), |_, _| Ok(true)).unwrap();
        assert!(retained.later.is_empty());
        assert!(Settlements::default().check_paid(&paid, |_| Ok(Some(lock))).is_err());
    }

    #[test]
    fn reopened_receipts_sharing_a_block_repeat_the_ancestry_read_only_on_a_new_cut() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let second = v2::LockRow { request: v2::Request { nonce: 2, source: h(70), ..lock.request }, intent_tx: h(181), ..lock };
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
        let opened = BTreeMap::from([(receipt.prefix.block, (receipt.prefix.root, daa)), (receipt.block, (h(56), receipt.daa))]);
        let verified = cold.reopened(h(35), opened, |_, _| Ok(true)).unwrap();
        let later = v2::LockRow { request: v2::Request { nonce: 2, source: h(47), ..lock.request }, intent_tx: h(181), ..lock };
        let payment = v2::Payment { tx: h(48), fee_tx: h(49), block: h(50), ..receipt };
        for accepted in [receipt.daa, receipt.daa + 1] {
            let mut current = Settlements::default();
            let same_block = v2::Payment { block: receipt.block, daa: accepted, ..payment };
            current.record(h(32), later.request.id().unwrap(), &later, same_block).unwrap();
            current.record(h(32), id, &lock, receipt).unwrap();
            assert_eq!(verified.check(&current, h(52), |_, _| panic!()).is_ok(), accepted == receipt.daa);
        }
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
