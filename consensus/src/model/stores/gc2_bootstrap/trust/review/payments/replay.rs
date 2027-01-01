//! A selected payment review consumes rows from the native state walk and
//! only drain edges for which the node re-executed the exact original delta.
//! Keep these observations private until the final publication fence.
use super::*;
use kaspa_consensus_core::api::Gc2ReviewedPaymentEdgeV3;

pub(super) struct Observed {
    locks: Vec<v1::LockRow>,
    payouts: Vec<v2::LockRow>,
    totals: Balances,
}

impl Observed {
    pub(super) fn rows(&self) -> External<'_> {
        External { locks: &self.locks, payouts: &self.payouts }
    }
}

fn reserved<T>(count: usize) -> io::Result<Vec<T>> {
    let mut rows = Vec::new();
    rows.try_reserve_exact(count).map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e))?;
    Ok(rows)
}

// Read the selected inventory in native key order. Retain an archived
// row only if its reservation lies beyond a displaced export's join.
// Archived and selected keys may interleave, even for a single block.
fn observed_rows<T: Copy + Eq, R>(
    archive: &[T],
    selected: impl Fn(&T) -> bool,
    visit: impl FnOnce(&mut dyn FnMut(&T) -> io::Result<()>) -> io::Result<R>,
) -> io::Result<(Vec<T>, R)> {
    let mut result = reserved(archive.len())?;
    let mut expected = archive.iter().enumerate().filter(|(_, row)| selected(row));
    let mut rejected = false;
    let checked = visit(&mut |row| {
        let Some((index, _)) = expected.next().filter(|(_, original)| !rejected && *original == row) else {
            rejected = true;
            return Err(invalid("external obligation differs from independent recovery history"));
        };
        result.extend_from_slice(&archive[result.len()..index]);
        result.push(*row);
        Ok(())
    })?;
    if rejected || expected.next().is_some() {
        return Err(invalid("external obligations or payments missing from selected recovery state"));
    }
    result.extend_from_slice(&archive[result.len()..]);
    Ok((result, checked))
}

impl External<'_> {
    #[cfg(test)]
    pub(super) fn observe(
        self,
        locks: impl FnOnce(&mut dyn FnMut(&v1::LockRow) -> io::Result<()>) -> io::Result<()>,
        payouts: impl FnOnce(&mut dyn FnMut(&v2::LockRow) -> io::Result<()>) -> io::Result<()>,
    ) -> io::Result<Observed> {
        self.observe_prefix(
            None,
            |visit| locks(visit).map(|_| ReplayHolds::default()),
            |visit| payouts(visit).map(|_| ReplayTotals::default()),
        )
    }

    fn observe_prefix(
        self,
        selected: Option<&BTreeSet<Hash64>>,
        locks: impl FnOnce(&mut dyn FnMut(&v1::LockRow) -> io::Result<()>) -> io::Result<ReplayHolds>,
        payouts: impl FnOnce(&mut dyn FnMut(&v2::LockRow) -> io::Result<()>) -> io::Result<ReplayTotals>,
    ) -> io::Result<Observed> {
        let retained = |block| selected.is_none_or(|blocks| blocks.contains(&block));
        // The selected lower bound includes every paid transaction.
        // Only unpaid reservations can be absent from the shared prefix.
        let (locks, legacy) = observed_rows(self.locks, |row| retained(row.block), locks)?;
        let (payouts, totals) = observed_rows(self.payouts, |row| row.paid.is_some() || retained(row.block), payouts)?;
        Ok(Observed { locks, payouts, totals: Balances { legacy, payouts: totals } })
    }

    // Use the same accepted contracts as check_external_settlement_v1.
    // The index walk validates stored terms and keys, but cannot itself
    // determine which profile was installed at each historical DAA.
    fn selected(
        self,
        state: &PalwChainStateV2,
        params: &Params,
        selected: Option<&BTreeSet<Hash64>>,
    ) -> io::Result<(Observed, Option<v1::LockPolicy>, Option<v2::PayoutPolicy>)> {
        let tip = state.last_point().map(|point| point.daa_score);
        let mut locks = None;
        let mut payouts = None;
        let rows = self.observe_prefix(
            selected,
            |visit| {
                state.review_external_locks_v1(|policy, row| {
                    selected_terms(&mut locks, *policy, tip, row.daa, None, |at| params.market_lock_policy_at(at))?;
                    visit(row)
                })
            },
            |visit| {
                state.review_external_payouts_v2(|policy, row| {
                    selected_terms(&mut payouts, *policy, tip, row.daa, row.paid.map(|payment| payment.daa), |at| {
                        params.market_external_payout_policy(at)
                    })?;
                    visit(row)
                })
            },
        )?;
        Ok((rows, locks, payouts))
    }

    #[cfg(test)]
    pub(super) fn exact(self, state: &PalwChainStateV2) -> io::Result<Observed> {
        Ok(self.selected(state, &kaspa_consensus_core::config::params::MAINNET_PARAMS, None)?.0)
    }
}

fn selected_terms<P: Copy + Eq>(
    checked: &mut Option<P>,
    stored: P,
    tip: Option<u64>,
    locked: u64,
    paid: Option<u64>,
    mut read: impl FnMut(u64) -> Option<P>,
) -> io::Result<()> {
    let tip = tip.ok_or_else(|| invalid("external obligation has no selected point"))?;
    if checked.is_some_and(|prior| prior != stored) {
        return Err(invalid("different external contracts within one selected inventory"));
    }
    for at in [checked.is_none().then_some(tip), (locked != tip).then_some(locked), paid.filter(|&at| at != tip && at != locked)]
        .into_iter()
        .flatten()
    {
        let policy = read(at).ok_or_else(|| super::super::super::unavailable("missing selected external settlement policy"))?;
        if policy != stored {
            return Err(invalid("selected external contract differs from its original terms"));
        }
    }
    *checked = Some(stored);
    Ok(())
}

fn observed_edge(cut: Publication, row: &Gc2ReviewedPaymentEdgeV3) -> io::Result<Edge<'_>> {
    if (row.tip, row.generation) != (cut.tip, cut.generation) {
        return Err(super::super::super::unavailable("payment edge belongs to a different selected publication"));
    }
    Ok(Edge { parent: row.parent, block: row.block, coinbase: row.coinbase, drain: &row.drain })
}

fn read_edge(
    cut: Publication,
    expected: &Edge<'_>,
    read: impl FnOnce(Hash64, Hash64) -> io::Result<Gc2ReviewedPaymentEdgeV3>,
) -> io::Result<Gc2ReviewedPaymentEdgeV3> {
    // Never give the reader an expected coinbase, parent or drain to
    // return in place of a missing body or an unavailable journal.
    let row = read(cut.tip, expected.block)?;
    if observed_edge(cut, &row)? != *expected {
        return Err(invalid("replayed payment edge differs from independent originals"));
    }
    Ok(row)
}

fn selected_edge(cut: Publication, edge: &Edge<'_>, reader: Reader<'_>) -> io::Result<Gc2ReviewedPaymentEdgeV3> {
    read_edge(cut, edge, |tip, child| reader.read_route(|native| native.gc2_read_payment_edge_v3(tip, child)))
}

// The first detached child's coinbase is archived, but its payable
// prefix is still determined by the common selected parent. Reopen that
// parent only. Neither a missing visit nor a stale route is an empty queue.
fn next_drain(rows: impl Iterator<Item = (Hash64, PalwPayoutV2)>) -> io::Result<Vec<(Hash64, PalwPayoutV2)>> {
    let mut prefix = reserved(PALW_V2_MAX_PAYOUTS_PER_BLOCK)?;
    prefix.extend(rows.take(PALW_V2_MAX_PAYOUTS_PER_BLOCK));
    Ok(prefix)
}

fn check_continuation(drain: &[(Hash64, PalwPayoutV2)], rows: impl Iterator<Item = (Hash64, PalwPayoutV2)>) -> io::Result<()> {
    if !rows.take(PALW_V2_MAX_PAYOUTS_PER_BLOCK).eq(drain.iter().copied()) {
        return Err(invalid("reviewed continuation differs from the selected export queue"));
    }
    Ok(())
}

// The selected state walk validates only the shared rows. The independently
// retained suffix can contain unpaid reservations which have since vanished.
// The common parent's terms constrain new reservations but cannot authorize
// them. Reopen the exact original terms at acceptance and at the old export,
// as in check_external_settlement_v1, without re-admitting shared rows.
struct Joined {
    drain: Vec<(Hash64, PalwPayoutV2)>,
    rows: Observed,
    daa: u64,
    locks: Option<v1::LockPolicy>,
    payouts: Option<v2::PayoutPolicy>,
}

impl Joined {
    fn detached_policy<P: Copy + Eq>(
        &self,
        selected: &BTreeSet<Hash64>,
        export: PaymentCut,
        rows: impl Iterator<Item = (Hash64, u64, Hash64)>,
        parent: Option<P>,
        mut read: impl FnMut(u64) -> Option<P>,
        id: impl Fn(&P) -> Hash64,
        missing: &'static str,
    ) -> io::Result<Option<P>> {
        let mut points = BTreeSet::new();
        let mut original = None;
        for (block, daa, policy) in rows {
            if selected.contains(&block) {
                continue;
            }
            if daa < self.daa || daa > export.daa || (block == export.block && daa != export.daa) {
                return Err(invalid("detached reservation outside the reviewed continuation"));
            }
            if original.replace(policy).is_some_and(|known| known != policy) {
                return Err(invalid("different policies for detached reservations of the same version"));
            }
            points.insert(daa);
        }
        let Some(original) = original else {
            // The detached export still carries its parent's rows even
            // when no later reservation required an acceptance lookup.
            if parent.is_some() && read(export.daa) != parent {
                return Err(super::super::super::unavailable(missing));
            }
            return Ok(None);
        };
        if parent.as_ref().is_some_and(|known| id(known) != original) {
            return Err(invalid("detached reservation contradicts its common parent policy"));
        }
        let policy = read(export.daa)
            .filter(|p| id(p) == original && parent.is_none_or(|known| known == *p))
            .ok_or_else(|| super::super::super::unavailable(missing))?;
        points.remove(&export.daa);
        if points.into_iter().any(|daa| read(daa) != Some(policy)) {
            return Err(super::super::super::unavailable(missing));
        }
        Ok(Some(policy))
    }

    fn check_detached(
        &self,
        selected: &BTreeSet<Hash64>,
        export: PaymentCut,
        lock_policy: impl FnMut(u64) -> Option<v1::LockPolicy>,
        payout_policy: impl FnMut(u64) -> Option<v2::PayoutPolicy>,
    ) -> io::Result<(Balances, u32)> {
        use kaspa_consensus_core::palw_state_v2::{external_lock, external_payout};
        let mut totals = self.rows.totals;
        let mut max_pending = self.payouts.map_or(0, |p| p.max_pending);
        let locks = self.rows.locks.iter().map(|r| (r.block, r.daa, r.request.policy));
        if let Some(policy) = self.detached_policy(
            selected,
            export,
            locks,
            self.locks,
            lock_policy,
            v1::LockPolicy::id,
            "missing original V1 recovery lock policy",
        )? {
            let archive = external_lock::retained_holds(&policy, &self.rows.locks)?;
            totals.legacy =
                self.rows.locks.iter().filter(|row| !selected.contains(&row.block)).try_fold(totals.legacy, ReplayHolds::with_lock)?;
            if totals.legacy != archive {
                return Err(invalid("detached V1 holds disagree with selected parent totals"));
            }
        }
        let payouts = self.rows.payouts.iter().filter(|r| r.paid.is_none()).map(|r| (r.block, r.daa, r.request.policy));
        if let Some(policy) = self.detached_policy(
            selected,
            export,
            payouts,
            self.payouts,
            payout_policy,
            v2::PayoutPolicy::id,
            "missing original V2 recovery payout policy",
        )? {
            max_pending = policy.max_pending;
            let archive = external_payout::retained_totals(&policy, &self.rows.payouts)?;
            // The last common state already includes every payment.
            // Only unpaid reservations can extend its balance here.
            totals.payouts = self
                .rows
                .payouts
                .iter()
                .filter(|row| row.paid.is_none() && !selected.contains(&row.block))
                .try_fold(totals.payouts, ReplayTotals::with_event)?;
            if totals.payouts != archive {
                return Err(invalid("detached reservations disagree with selected parent totals"));
            }
        }
        Ok((totals, max_pending))
    }
}

fn selected_parent(
    params: &Params,
    reader: Reader<'_>,
    cut: Publication,
    parent: Hash64,
    archive: External<'_>,
    selected: &BTreeSet<Hash64>,
) -> io::Result<Joined> {
    reader.read_route(|native| {
        let mut visited = false;
        let mut prefix = None;
        native.palw_tb1_read_schedule_state(cut.tip, parent, &mut |state| {
            prefix = None;
            let point = state
                .last_point()
                .filter(|p| p.block == parent)
                .ok_or_else(|| invalid("wrong common parent for displaced payments"))?;
            if std::mem::replace(&mut visited, true) {
                return Err(invalid("repeated common parent for displaced payments"));
            }
            let (rows, locks, payouts) = archive.selected(state, params, Some(selected))?;
            let drain = next_drain(state.pending_payouts_iter().map(|(&id, &row)| (id, row)))?;
            prefix = Some(Joined { drain, rows, daa: point.daa_score, locks, payouts });
            Ok(())
        })?;
        prefix.ok_or_else(|| super::super::super::unavailable("missing common payment parent queue"))
    })
}

// A detached export remains the independently reviewed end of the
// commitment, never a selected point. Only use its original tail beyond
// the exact join. Missing native history before that join is a hold.
fn displaced_edges<'a>(
    cut: Publication,
    current: Publication,
    prior: Hash64,
    through: Hash64,
    original: &[Edge<'a>],
    native: &'a [Gc2ReviewedPaymentEdgeV3],
    prefix: &'a [(Hash64, PalwPayoutV2)],
) -> io::Result<Vec<Edge<'a>>> {
    confirm_publication(cut, current)?;
    if native.len() >= original.len() {
        return Err(invalid("missing detached recovery payment tail"));
    }
    let mut rows = reserved(original.len())?;
    for row in native {
        rows.push(observed_edge(cut, row)?);
    }
    if rows.as_slice() != &original[..native.len()] || rows.last().map_or(prior, |edge| edge.block) != through {
        return Err(invalid("native payment replay differs from the selected recovery prefix"));
    }
    let first = original[native.len()];
    if first.parent != through || first.drain != prefix {
        return Err(invalid("first displaced payment differs from the selected parent queue"));
    }
    rows.push(Edge { drain: prefix, ..first });
    rows.extend_from_slice(&original[native.len() + 1..]);
    Ok(rows)
}

pub(in super::super) struct Replay<'a> {
    cut: Publication,
    opening: Opening<'a>,
    old: ManifestV1,
    corrected: ManifestV1,
    export: PaymentCut,
    edges: Vec<Gc2ReviewedPaymentEdgeV3>,
    prior: Observed,
    pub(in super::super) prior_root: Hash64,
    target: Observed,
    installed: Observed,
    max_pending: u32,
    pub(in super::super) authenticated: u64,
}

// This result is local to one replay. Neither a release pin nor a
// successful check of an earlier archive can supply the current result.
#[must_use]
#[cfg_attr(test, derive(Debug))]
pub(in super::super) struct Recomputed<'a> {
    key: Binding<'a>,
    cut: Publication,
    export: PaymentCut,
    prior_root: Hash64,
    authenticated: u64,
    required: usize,
}

impl Recomputed<'_> {
    pub(in super::super) fn consume(self, record: &CheckedRecord<'_>, current: Publication) -> io::Result<(Hash64, u64, usize)> {
        confirm_publication(self.cut, current)?;
        // A later read of the same block can describe different heads or
        // ordering. Consume the complete cut used by the release function.
        if self.key != Binding::of(record.approved)
            || self.export != PaymentCut::from_approved(record.approved, &record.export)
            || self.export.anchor.block != record.target.block
            || (self.export.block == record.target.block && self.authenticated != record.export.timestamp)
        {
            return Err(invalid("payment replay belongs to another independent approval or export"));
        }
        Ok((self.prior_root, self.authenticated, self.required))
    }
}

impl<'a> Replay<'a> {
    pub(in super::super) fn verify(self, current: Publication) -> io::Result<Recomputed<'a>> {
        confirm_publication(self.cut, current)?;
        let mut edges = reserved(self.edges.len())?;
        for row in &self.edges {
            edges.push(observed_edge(current, row)?);
        }
        let observed = Opening {
            key: self.opening.key,
            verifier: self.opening.verifier,
            payments: &edges,
            prior_external: self.prior.rows(),
            corrected_external: self.target.rows(),
            exported_external: (self.corrected.block != self.export.block).then(|| (self.export.block, self.installed.rows())),
        };
        if observed.payments != self.opening.payments
            || observed.prior_external != self.opening.prior_external
            || observed.corrected_external != self.opening.corrected_external
            || observed.exported_external != self.opening.exported_external
            || self.installed.rows()
                != observed.corrected_external.installed(self.corrected.block, self.export.block, observed.exported_external)?
        {
            return Err(invalid("native payment openings changed before verification"));
        }
        let required = observed.recompute_observed(
            self.old,
            self.prior_root,
            self.corrected,
            self.export,
            [self.prior.totals, self.target.totals, self.installed.totals],
            self.max_pending,
        )?;
        Ok(Recomputed {
            key: self.opening.key,
            cut: current,
            export: self.export,
            prior_root: self.prior_root,
            authenticated: self.authenticated,
            required,
        })
    }

    pub(in super::super) fn installed_rows(&self) -> Inherited<'_> {
        Inherited::Selected(self.installed.rows(), self.export.block)
    }
}

impl<'a> Opening<'a> {
    // A reviewed export can end exactly at the branch point. It has
    // no outgoing edge of its own to compare with a longer export. The
    // latter can cover the same or either adjacent recovery. Compare
    // only its immediate child, never require it to be selected.
    fn continuation<'b>(
        self,
        rows: &[Opening<'b>],
        anchor: Hash64,
        parent: Hash64,
        shared: usize,
    ) -> io::Result<Option<&'b [(Hash64, PalwPayoutV2)]>> {
        let prefix = self.payments.get(..shared).ok_or_else(|| invalid("invalid shared payment prefix"))?;
        let prior = self.payments.first().map_or(anchor, |edge| edge.parent);
        if prefix.last().map_or(prior, |edge| edge.block) != parent {
            return Err(invalid("recovery continuation starts at another parent"));
        }
        let after_pin = prefix.len() - anchor_boundary(prior, anchor, prefix)?;
        let mut next = None;
        for other in rows {
            if other.key.record_sha256 == self.key.record_sha256 {
                continue;
            }
            let edge = if (other.key.old, other.key.corrected) == (self.key.old, self.key.corrected) {
                other.payments.get(shared)
            } else if other.key.old == self.key.corrected {
                if other.payments.first().is_some_and(|edge| edge.parent != anchor) {
                    return Err(invalid("successor payment history starts outside the corrected origin"));
                }
                other.payments.get(after_pin)
            } else if other.key.corrected == self.key.old {
                // An earlier physical export can run past our tip. Its
                // corrected pin is our starting block, not its first edge.
                // shared_history already excluded rejoining forks. The
                // parent check below therefore excludes an earlier split.
                let origin = other.payments.first().map_or(prior, |edge| edge.parent);
                let start = anchor_boundary(origin, prior, other.payments)?;
                other.payments[start..].get(shared)
            } else {
                continue;
            };
            let Some(edge) = edge.filter(|edge| edge.parent == parent) else { continue };
            if edge.drain.len() > PALW_V2_MAX_PAYOUTS_PER_BLOCK
                || next.replace(edge.drain).is_some_and(|previous| previous != edge.drain)
            {
                return Err(invalid("independent recovery continuations disagree at the export"));
            }
        }
        Ok(next)
    }

    fn read_anchors(
        self,
        guard: &Guard,
        target: ManifestV1,
        approved: &Approved<'_>,
        cut: Publication,
        params: &Params,
        reader: Reader<'_>,
    ) -> io::Result<(Observed, Observed, u64, Hash64)> {
        if self.key != Binding::of(approved) || target.digest()? != self.key.corrected || guard.manifest.digest()? != self.key.old {
            return Err(invalid("payment inspection belongs to another approval"));
        }

        // The predecessor manifest may commit a wrapper around the
        // inner root. Take the signing root from the same verified state
        // which supplied the original reservations, never the manifest.
        guard.reviewing(Progress::PriorPayments);
        let (old_ms, (prior, prior_root)) = reader.read_route(|native| {
            Point::anchor(guard.manifest, None)
                .inspect(guard, native, params, cut.tip, |s| Ok((self.prior_external.selected(s, params, None)?.0, s.state_root())))
        })?;
        guard.check_predecessor_time(old_ms)?;
        guard.reviewing(Progress::Obligations);
        let (authenticated, corrected) = reader.read_route(|native| {
            Point::anchor(target, Some(approved.paid_reference)).inspect(guard, native, params, cut.tip, |s| {
                self.prior_external.inherited(s)?;
                self.corrected_external.selected(s, params, None).map(|result| result.0)
            })
        })?;
        if authenticated == 0 || authenticated > target.issued_ms {
            return Err(invalid("independently reviewed payment anchors have different times"));
        }
        Ok((prior, corrected, authenticated, prior_root))
    }

    // A reorg above a confirmed origin can displace the later export.
    // Replay all common blocks, including any native payments after the
    // last external receipt. The edge reader checks ancestry, the body,
    // exact delta, ordered drain and consensus faults on each parent.
    pub(in super::super) fn replay_protected_prefix(
        self,
        guard: &Guard,
        target: ManifestV1,
        approved: &Approved<'_>,
        export: PaymentCut,
        cut: Publication,
        params: &Params,
        reader: Reader<'_>,
    ) -> io::Result<(Inherited<'a>, Recomputed<'a>)> {
        let (prior, corrected, authenticated, prior_root) = self.read_anchors(guard, target, approved, cut, params, reader)?;
        guard.reviewing(Progress::PaidCommitment);
        let _ = self.require_verifier()?;
        guard.reviewing(Progress::Payments);
        let mut native = Vec::new();
        let prefix = self.read_displaced_prefix(
            guard.manifest,
            target,
            export,
            |edge| {
                native.try_reserve(1).map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e))?;
                native.push(selected_edge(cut, edge, reader)?);
                Ok(())
            },
            |block| reader.ancestor(block, cut.tip),
        )?;
        let Inherited::Displaced { through, rows: archived, selected } = &prefix else {
            return Err(invalid("expected a displaced recovery payment export"));
        };
        guard.reviewing(Progress::ExternalPayments);
        let join = selected_parent(params, reader, cut, *through, *archived, selected)?;
        let (exported_totals, max_pending) = join.check_detached(
            selected,
            export,
            |daa| params.market_lock_policy_at(daa),
            |daa| params.market_external_payout_policy(daa),
        )?;
        let Joined { drain, rows: observed_rows, .. } = join;
        guard.reviewing(Progress::Payments);
        if let Some(expected) = self.continuation(INDEPENDENT, target.block, *through, native.len())? {
            check_continuation(expected, drain.iter().copied())?;
        }
        let rows = displaced_edges(cut, publication(reader)?, guard.manifest.block, *through, self.payments, &native, &drain)?;
        // Both protected points were opened on this publication. The
        // orphaned export itself must never be passed to a live reader.
        let observed = Opening {
            key: self.key,
            verifier: self.verifier,
            payments: &rows,
            prior_external: prior.rows(),
            corrected_external: corrected.rows(),
            exported_external: Some((export.block, observed_rows.rows())),
        };
        guard.reviewing(Progress::PaidCommitment);
        let required = observed.recompute_observed(
            guard.manifest,
            prior_root,
            target,
            export,
            [prior.totals, corrected.totals, exported_totals],
            max_pending,
        )?;
        let checked = Recomputed { key: self.key, cut, export, prior_root, authenticated, required };
        Ok((prefix, checked))
    }

    pub(in super::super) fn replay(
        self,
        guard: &Guard,
        target: ManifestV1,
        approved: &Approved<'_>,
        export: &ReviewTip,
        cut: Publication,
        params: &Params,
        reader: Reader<'_>,
    ) -> io::Result<Replay<'a>> {
        continuity([guard.manifest.block, target.block, export.block, cut.tip], |a, b| reader.ancestor(a, b))?;
        let (prior, corrected, authenticated, prior_root) = self.read_anchors(guard, target, approved, cut, params, reader)?;
        guard.reviewing(Progress::Payments);
        let mut edges = reserved(self.payments.len())?;
        through_export(
            guard.manifest.block,
            target.block,
            export.block,
            self.payments,
            |edge| {
                edges.push(selected_edge(cut, edge, reader)?);
                Ok(())
            },
            || guard.reviewing(Progress::PhysicalPayments),
        )?;
        let exported = Point::export(export);
        guard.reviewing(Progress::ExternalPayments);
        let expected = self.corrected_external.installed(target.block, export.block, self.exported_external)?;
        let continuation = self.continuation(INDEPENDENT, target.block, export.block, edges.len())?;
        let (export_ms, (installed, _, payouts)) = reader.read_route(|native| {
            exported.inspect(guard, native, params, cut.tip, |s| {
                self.corrected_external.inherited(s)?;
                if let Some(drain) = continuation {
                    check_continuation(drain, s.pending_payouts_iter().map(|(&id, &row)| (id, row)))?;
                }
                expected.selected(s, params, None)
            })
        })?;
        if export_ms != export.timestamp {
            return Err(invalid("independently reviewed payment points have different times"));
        }
        Ok(Replay {
            cut,
            opening: self,
            old: guard.manifest,
            corrected: target,
            export: PaymentCut::from_approved(approved, export),
            edges,
            prior,
            prior_root,
            target: corrected,
            installed,
            max_pending: payouts.map_or(0, |p| p.max_pending),
            authenticated,
        })
    }
}

#[cfg(test)]
#[test]
fn selected_payment_verification_requires_replayed_edges_and_the_same_publication() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path()).manifest;
    let h = Hash64::from_u64_word;
    let corrected = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: h(3), ..old };
    let cut = Publication { tip: h(4), generation: 5, import_epoch: 6 };
    let drain = [(h(7), PalwPayoutV2 { payload: h(8), amount: 9 })];
    let first = Edge { parent: old.block, block: corrected.block, coinbase: h(10), drain: &[] };
    let second = Edge { parent: corrected.block, block: cut.tip, coinbase: h(11), drain: &drain };
    let edges = [first, second];
    let empty = External { locks: &[], payouts: &[] };
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: corrected.digest().unwrap(),
            record_sha256: "a",
            generation_sha256: "b",
            commitment: h(12),
        },
        verifier: Some(|old, corrected, export, history, _, _, suffix| {
            if history.prior != (v2::Prefix { block: old.block, root: PalwChainStateV2::genesis().state_root() }) {
                return Err(invalid("replayed old signing root changed"));
            }
            let rows = history.edges;
            assert_eq!(rows.len(), 2);
            assert_eq!((rows[0].parent, rows[0].block, rows[1].block), (old.block, corrected.block, export.block));
            assert!(rows[0].drain.is_empty());
            assert_eq!(rows[1].drain[0].1.amount, 9);
            assert_eq!(suffix.unwrap().0, export.block);
            Ok(Hash64::from_u64_word(12))
        }),
        payments: &edges,
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((cut.tip, empty)),
    };
    let native = PalwChainStateV2::genesis();
    let observed = || Replay {
        cut,
        opening,
        old,
        corrected,
        export: PaymentCut::at(corrected.block, cut.tip),
        edges: edges
            .iter()
            .map(|edge| Gc2ReviewedPaymentEdgeV3 {
                tip: cut.tip,
                generation: cut.generation,
                parent: edge.parent,
                block: edge.block,
                coinbase: edge.coinbase,
                drain: edge.drain.to_vec(),
            })
            .collect(),
        prior: empty.exact(&native).unwrap(),
        prior_root: native.state_root(),
        target: empty.exact(&native).unwrap(),
        installed: empty.exact(&native).unwrap(),
        max_pending: 0,
        authenticated: 10,
    };
    assert_eq!(observed().verify(cut).unwrap().required, 1);
    // Even an exact edge and matching rows cannot carry a stale total
    // from another visit of any of the three authenticated points.
    let stale = ReplayTotals::default().with_event(&payout_fixture().0).unwrap();
    for at in 0..3 {
        let mut changed = observed();
        changed.opening.verifier = Some(|_, _, _, _, _, _, _| panic!("unmatched totals reached the release verifier"));
        [&mut changed.prior, &mut changed.target, &mut changed.installed][at].totals.payouts = stale;
        assert!(changed.verify(cut).is_err());
    }
    let mut stale_root = observed();
    stale_root.prior_root = old.roots.state;
    assert!(stale_root.verify(cut).is_err());
    assert!(observed().verify(Publication { import_epoch: 7, ..cut }).is_err());
    let mut skipped = observed();
    skipped.edges.remove(0);
    assert!(skipped.verify(cut).is_err());
    let mut moved = observed();
    moved.edges[1].coinbase = h(21);
    assert!(moved.verify(cut).is_err());
    let mut incomplete = observed();
    incomplete.edges[1].drain.clear();
    assert!(incomplete.verify(cut).is_err());
    let mut stale = observed();
    stale.edges[0].generation += 1;
    assert_eq!(stale.verify(cut).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let mut no_verifier = observed();
    no_verifier.opening.verifier = None;
    assert_eq!(no_verifier.verify(cut).unwrap_err().kind(), io::ErrorKind::WouldBlock);
}

#[cfg(test)]
#[test]
fn switch_requires_the_recomputed_current_export_and_the_same_authorized_cause_record() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(dir.path());
    let h = Hash64::from_u64_word;
    let old = guard.manifest;
    let corrected = ManifestV1 { generation: 2, previous: old.digest().unwrap(), ..old };
    let rejected = ManifestV1 { expires_ms: old.expires_ms + 1, ..old };
    let pair = borsh::to_vec(&(old, rejected)).unwrap();
    let name = format!("conflicting-manifest-{}", rejected.digest().unwrap());
    let digest = sha256_reader(pair.as_slice()).unwrap();
    let causes = [Cause { name: &name, original: Original { sha256: &digest, bytes: pair.len() as u64 } }];
    let native = PalwChainStateV2::genesis();
    let approved = Approved {
        old: guard.release,
        corrected: Release { digest: corrected.digest().unwrap(), ..guard.release },
        local_handoff: true,
        decoder: Some(record::fixture),
        record: Original { sha256: "record", bytes: 42 },
        generation_sha256: "generation",
        original_end_ms: corrected.expires_ms,
        paid_reference: native.state_root(),
        profile: corrected.roots.policy,
        anchor: corrected.block,
        state: corrected.roots.state,
        certified: corrected.roots.authorization_index,
        liabilities: corrected.roots.liabilities,
        paid: h(15),
        causes: &causes,
    };
    let cut = Publication { tip: corrected.block, generation: 5, import_epoch: 6 };
    let empty = External { locks: &[], payouts: &[] };
    let replay = |selection| {
        Replay {
            cut: selection,
            old,
            corrected,
            opening: Opening {
                key: Binding::of(&approved),
                verifier: Some(|_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(15))),
                payments: &[],
                prior_external: empty,
                corrected_external: empty,
                exported_external: None,
            },
            export: PaymentCut {
                anchor: v2::Prefix { block: corrected.block, root: native.state_root() },
                inner: native.state_root(),
                ..PaymentCut::at_anchor(corrected)
            },
            edges: vec![],
            prior: empty.exact(&native).unwrap(),
            prior_root: native.state_root(),
            target: empty.exact(&native).unwrap(),
            installed: empty.exact(&native).unwrap(),
            max_pending: 0,
            authenticated: 10,
        }
        .verify(selection)
        .unwrap()
    };
    let export = || ReviewTip {
        block: corrected.block,
        timestamp: 10,
        daa: corrected.daa,
        blue: corrected.position,
        utxo: corrected.roots.utxo,
        evm: corrected.roots.evm,
        inner: native.state_root(),
        palw: corrected.roots.state,
        liabilities: corrected.roots.liabilities,
        materials: Gc2ReviewedMaterialsV3 { root: corrected.roots.materials, source_references: 0, required_source_pairs: 0 },
        predecessor: old.block,
        schedule: String::new(),
        certified_index: corrected.roots.authorization_index,
        effective_order: h(18),
        secure_head: corrected.block,
        confirmed_head: corrected.block,
    };
    let finish = |record: &Approved<'_>, selection, current| {
        let assessment = remediation::Assessment::local_fixture(current, &causes, old, &pair).unwrap();
        let checked = CheckedRecord { approved: record, target: corrected, export: export() };
        assessment.conclude(&checked, replay(selection), current)
    };
    assert_eq!(finish(&approved, cut, cut).unwrap().0, Some(10));
    assert_eq!(finish(&Approved { local_handoff: false, ..approved }, cut, cut).unwrap().0, None);
    for other in [
        Approved { record: Original { sha256: "other", ..approved.record }, ..approved },
        Approved { generation_sha256: "other", ..approved },
        Approved { paid: h(19), ..approved },
        Approved { paid_reference: h(21), ..approved },
    ] {
        assert!(finish(&other, cut, cut).is_err());
    }
    let newer = Publication { tip: h(20), ..cut };
    for stale in [newer, Publication { generation: 6, ..cut }, Publication { import_epoch: 7, ..cut }] {
        assert_eq!(finish(&approved, cut, stale).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    // The same historical export may still be required as an archive.
    let checked = CheckedRecord { approved: &approved, target: corrected, export: export() };
    assert!(replay(newer).consume(&checked, newer).is_ok());
    for changed in [
        ReviewTip { timestamp: 11, ..export() },
        ReviewTip { daa: corrected.daa + 1, ..export() },
        ReviewTip { inner: h(32), ..export() },
        ReviewTip { effective_order: h(33), ..export() },
        ReviewTip { secure_head: h(34), ..export() },
        ReviewTip { confirmed_head: h(35), ..export() },
    ] {
        let record = CheckedRecord { export: changed, ..checked };
        assert!(replay(newer).consume(&record, newer).is_err());
        let assessment = remediation::Assessment::local_fixture(cut, &causes, old, &pair).unwrap();
        assert!(assessment.conclude(&record, replay(cut), cut).is_err());
    }
    assert!(finish(&approved, newer, newer).is_err());
}

#[cfg(test)]
#[test]
fn historical_payment_replay_keeps_the_anchor_clock_separate_from_a_later_export() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(dir.path());
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { generation: 2, previous: guard.operator, block: h(3), ..guard.manifest };
    let approved = Approved {
        corrected: Release { digest: target.digest().unwrap(), ..guard.release },
        anchor: target.block,
        ..super::super::tests::approval_fixture(guard.release)
    };
    let export = ReviewTip {
        block: h(4),
        timestamp: 30,
        daa: target.daa + 1,
        blue: target.position + 1,
        utxo: h(5),
        evm: h(6),
        inner: h(7),
        palw: h(8),
        liabilities: h(9),
        materials: Gc2ReviewedMaterialsV3 { root: h(10), source_references: 0, required_source_pairs: 0 },
        predecessor: guard.manifest.block,
        schedule: String::new(),
        certified_index: target.roots.authorization_index,
        effective_order: h(11),
        secure_head: h(4),
        confirmed_head: target.block,
    };
    let mut record = CheckedRecord { approved: &approved, target, export };
    let cut = Publication { tip: h(12), generation: 5, import_epoch: 6 };
    let original = PaymentCut::from_approved(&approved, &record.export);
    let replay =
        || Recomputed { key: Binding::of(&approved), cut, export: original, prior_root: h(14), authenticated: 9, required: 1 };
    assert_eq!(replay().consume(&record, cut).unwrap(), (h(14), 9, 1));
    record.target.block = h(13);
    assert!(replay().consume(&record, cut).is_err());
    record.target = target;
    record.export.confirmed_head = record.export.block;
    assert!(replay().consume(&record, cut).is_err());
}

#[cfg(test)]
#[test]
fn shorter_recovery_replays_the_predecessor_drain_after_the_exact_shared_prefix() {
    let h = Hash64::from_u64_word;
    let empty = External { locks: &[], payouts: &[] };
    let queue = [(h(20), PalwPayoutV2 { payload: h(21), amount: 17 })];
    let old = Edge { parent: h(1), block: h(2), coinbase: h(11), drain: &[] };
    let pin = Edge { parent: old.block, block: h(3), coinbase: h(12), drain: &[] };
    let common = Edge { parent: pin.block, block: h(4), coinbase: h(13), drain: &[] };
    let child = Edge { parent: common.block, block: h(5), coinbase: h(14), drain: &queue };
    let tail = Edge { parent: child.block, block: h(6), coinbase: h(15), drain: &[] };
    let history = [old, pin, common, child, tail];
    let prior = Opening {
        key: Binding { old: h(30), corrected: h(31), record_sha256: "a", generation_sha256: "one", commitment: h(50) },
        verifier: None,
        payments: &history,
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((tail.block, empty)),
    };
    let next = Opening {
        key: Binding { old: prior.key.corrected, corrected: h(32), record_sha256: "b", generation_sha256: "two", commitment: h(51) },
        payments: &history[2..3],
        exported_external: None,
        ..prior
    };
    for rows in [[next, prior], [prior, next]] {
        let selected = lookup(&rows, next.key, common.block).unwrap();
        let required = selected.continuation(&rows, common.block, common.block, 1).unwrap().unwrap();
        check_continuation(required, queue.iter().copied()).unwrap();
        assert!(check_continuation(required, std::iter::empty()).is_err());
        assert!(check_continuation(required, [(h(20), PalwPayoutV2 { amount: 18, ..queue[0].1 })].into_iter()).is_err());
    }
    // A displaced suffix still checks the first child after the join.
    let fork = [common, Edge { block: h(7), coinbase: h(16), ..child }];
    let displaced = Opening { payments: &fork, exported_external: Some((h(7), empty)), ..next };
    assert_eq!(displaced.continuation(&[prior], common.block, common.block, 1).unwrap(), Some(queue.as_slice()));
    // If the branch split before our terminal block, the old queue does
    // not constrain that block. Stopping at the pin checks its empty drain.
    let branch = [Edge { block: h(8), coinbase: h(17), ..common }];
    let separate = Opening { payments: &branch, ..next };
    assert!(separate.continuation(&[prior], h(8), h(8), 1).unwrap().is_none());
    let same_point = Opening { payments: &[], ..next };
    assert!(same_point.continuation(&[prior], pin.block, pin.block, 0).unwrap().unwrap().is_empty());
}

#[cfg(test)]
#[test]
fn recovery_export_and_successor_must_agree_on_the_selected_parents_next_drain_only() {
    let h = Hash64::from_u64_word;
    let empty = External { locks: &[], payouts: &[] };
    let drain = [(h(20), PalwPayoutV2 { payload: h(21), amount: 10 })];
    let header = Edge { parent: h(1), block: h(2), coinbase: h(12), drain: &[] };
    let shared = Edge { parent: header.block, block: h(3), coinbase: h(13), drain: &[] };
    let child = Edge { parent: shared.block, block: h(4), coinbase: h(14), drain: &drain };
    let sibling = Edge { block: h(5), coinbase: h(15), ..child };
    let tail = Edge { parent: sibling.block, block: h(6), coinbase: h(16), drain: &[] };
    let left = [header, shared, child, Edge { parent: child.block, block: h(7), coinbase: h(17), drain: &drain }];
    let right = [header, shared, sibling, tail];
    let first = Opening {
        key: Binding { old: h(30), corrected: h(31), record_sha256: "a", generation_sha256: "one", commitment: h(50) },
        verifier: None,
        payments: &left[..2],
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((shared.block, empty)),
    };
    let longer = Opening {
        key: Binding { record_sha256: "b", generation_sha256: "two", commitment: h(51), ..first.key },
        payments: &left,
        exported_external: Some((h(7), empty)),
        ..first
    };
    let branch = Opening {
        key: Binding { record_sha256: "c", generation_sha256: "three", commitment: h(52), ..first.key },
        payments: &right,
        exported_external: Some((tail.block, empty)),
        ..first
    };
    let next = Opening {
        key: Binding { old: first.key.corrected, corrected: h(32), record_sha256: "d", generation_sha256: "four", commitment: h(53) },
        payments: &right[1..],
        ..branch
    };
    longer.shared_history(branch, header.block).unwrap();
    let rows = [first, longer, branch, next];
    for source in [first, longer] {
        let observed = source.continuation(&rows, header.block, shared.block, 2).unwrap().unwrap();
        check_continuation(observed, drain.iter().copied()).unwrap();
        assert!(check_continuation(observed, std::iter::empty()).is_err());
        assert!(source.continuation(&rows, header.block, h(99), 2).is_err());
    }
    let changed = [header, shared, Edge { drain: &[], ..sibling }, tail];
    let wrong = Opening { payments: &changed, ..branch };
    let wrong_next = Opening { payments: &changed[1..], ..next };
    assert!(longer.shared_history(wrong, header.block).is_err());
    for conflict in [wrong, wrong_next] {
        for candidates in [[longer, conflict], [conflict, longer]] {
            assert!(first.continuation(&candidates, header.block, shared.block, 2).is_err());
        }
    }
    // A missing continuation differs from an explicitly empty one.
    assert!(first.continuation(&[first], header.block, shared.block, 2).unwrap().is_none());
    let empty_drain = first.continuation(&[wrong_next], header.block, shared.block, 2).unwrap().unwrap();
    assert!(check_continuation(empty_drain, drain.iter().copied()).is_err());
    check_continuation(empty_drain, std::iter::empty()).unwrap();
    let wrong_parent = Opening { payments: &changed, ..next };
    assert!(first.continuation(&[wrong_parent], header.block, shared.block, 2).is_err());
    // A sibling that already forked at the corrected pin does not
    // prescribe any payment from the later physical export.
    let earlier = [Edge { parent: header.block, ..sibling }, tail];
    let fork = Opening { payments: &earlier, ..next };
    assert!(first.continuation(&[fork], header.block, shared.block, 2).unwrap().is_none());
}

#[cfg(test)]
#[test]
fn displaced_payment_recomputation_uses_native_rows_through_the_exact_join_only() {
    let h = Hash64::from_u64_word;
    let cut = Publication { tip: h(1), generation: 2, import_epoch: 3 };
    let drain = [(h(4), PalwPayoutV2 { payload: h(5), amount: 6 })];
    let archive = [
        Edge { parent: h(7), block: h(8), coinbase: h(9), drain: &drain },
        Edge { parent: h(8), block: h(10), coinbase: h(11), drain: &[] },
        Edge { parent: h(10), block: h(12), coinbase: h(13), drain: &drain },
    ];
    let mut observed: Vec<_> = archive
        .iter()
        .map(|edge| Gc2ReviewedPaymentEdgeV3 {
            tip: cut.tip,
            generation: cut.generation,
            parent: edge.parent,
            block: edge.block,
            coinbase: edge.coinbase,
            drain: edge.drain.to_vec(),
        })
        .collect();
    let prefix = next_drain(drain.iter().copied()).unwrap();
    let rows = displaced_edges(cut, cut, h(7), h(10), &archive, &observed[..2], &prefix).unwrap();
    assert_eq!(rows.as_slice(), &archive[..]);
    assert_eq!(rows[0].drain.as_ptr(), observed[0].drain.as_ptr());
    assert_ne!(rows[0].drain.as_ptr(), archive[0].drain.as_ptr());
    assert_ne!(rows[2].drain.as_ptr(), archive[2].drain.as_ptr());
    assert_eq!(rows[2].drain.as_ptr(), prefix.as_ptr());
    drop(rows);
    // An empty drain is still a mandatory observation at the join.
    assert!(displaced_edges(cut, cut, h(7), h(10), &archive, &observed[..1], &prefix).is_err());
    assert!(displaced_edges(cut, cut, h(7), h(8), &archive, &observed[..2], &prefix).is_err());
    assert!(displaced_edges(cut, cut, h(7), h(12), &archive, &observed, &prefix).is_err());
    let changed = Publication { import_epoch: cut.import_epoch + 1, ..cut };
    assert_eq!(
        displaced_edges(cut, changed, h(7), h(10), &archive, &observed[..2], &prefix).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    observed[0].drain[0].1.amount += 1;
    assert!(displaced_edges(cut, cut, h(7), h(10), &archive, &observed[..2], &prefix).is_err());
    observed[0].generation += 1;
    assert_eq!(
        displaced_edges(cut, cut, h(7), h(10), &archive, &observed[..2], &prefix).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(displaced_edges(cut, cut, h(7), h(7), &archive, &[], &prefix).unwrap().as_slice(), &archive[..]);
}

#[cfg(test)]
#[test]
fn displaced_recomputation_reopens_paid_and_pending_rows_at_the_join_and_retains_only_the_detached_tail() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path()).manifest;
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), ..old };
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let legacy = legacy_fixture(lock);
    let join = h(30);
    let export = PaymentCut::at(target.block, h(31));
    let edges = [
        Edge { parent: old.block, block: lock.block, coinbase: h(40), drain: &[] },
        Edge { parent: lock.block, block: receipt.prefix.block, coinbase: h(41), drain: &[] },
        Edge { parent: receipt.prefix.block, block: receipt.block, coinbase: h(42), drain: &[] },
        Edge { parent: receipt.block, block: join, coinbase: h(43), drain: &[] },
        Edge { parent: join, block: export.block, coinbase: h(44), drain: &[] },
    ];
    let mut locks = [1, 2, 3].map(|nonce| v1::LockRow {
        request: v1::Request { nonce, source: h(50 + nonce), ..legacy.request },
        source_tx: h(80 + nonce),
        intent_tx: h(90 + nonce),
        block: export.block,
        daa: export.daa,
        ..legacy
    });
    locks.sort_by_key(|row| row.request.id().unwrap().as_bytes());
    locks[1].block = join;
    let mut payouts = [1, 2, 3, 4].map(|nonce| v2::LockRow {
        request: v2::Request { nonce, source: fixture_source(h(100 + nonce), 0), ..lock.request },
        source_tx: h(100 + nonce),
        fee_tx: h(110 + nonce),
        intent_tx: h(120 + nonce),
        block: export.block,
        daa: export.daa,
        ..lock
    });
    payouts.sort_by_key(|row| row.request.id().unwrap().as_bytes());
    payouts[0].block = lock.block;
    payouts[0].daa = lock.daa;
    payouts[0].paid = Some(receipt);
    payouts[2].block = join;
    let empty = External { locks: &[], payouts: &[] };
    let archive = External { locks: &locks, payouts: &payouts };
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: target.digest().unwrap(),
            record_sha256: "record",
            generation_sha256: "generation",
            commitment: h(75),
        },
        verifier: Some(|_, _, at, _, _, _, rows| {
            let (block, rows) = rows.unwrap();
            assert_eq!(block, at.block);
            assert_eq!((rows.locks.len(), rows.payouts.len()), (3, 4));
            assert!(rows.payouts[0].paid.is_some());
            assert_eq!(rows.payouts[1].block, at.block);
            Ok(Hash64::from_u64_word(75))
        }),
        payments: &edges,
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((export.block, archive)),
    };
    let prefix = opening.read_displaced_prefix(old, target, export, |_| Ok(()), |block| Ok(block == join)).unwrap();
    let Inherited::Displaced { through, selected, .. } = prefix else { panic!() };
    assert_eq!(through, join);
    // The paid lock does not appear in the set of pending lock blocks.
    assert_eq!(selected, BTreeSet::from([join]));
    let inspect = |v1: &[v1::LockRow], v2: &[v2::LockRow]| {
        archive.observe_prefix(
            Some(&selected),
            |visit| v1.iter().try_for_each(visit).map(|_| ReplayHolds::default()),
            |visit| v2.iter().try_for_each(visit).map(|_| ReplayTotals::default()),
        )
    };
    let pending = [locks[1]];
    let current = [payouts[0], payouts[2]];
    let observed = inspect(&pending, &current).unwrap();
    assert_eq!(observed.rows(), archive);
    let merged = Opening { exported_external: Some((export.block, observed.rows())), ..opening };
    assert_eq!(merged.recompute(old, h(16), target, export).unwrap(), 3);
    assert!(inspect(&[], &current).is_err());
    assert!(inspect(&locks, &current).is_err());
    assert!(inspect(&pending, &current[1..]).is_err());
    assert!(inspect(&pending, &current[..1]).is_err());
    assert!(inspect(&pending, &[current[1], current[0]]).is_err());
    assert!(inspect(&pending, &payouts).is_err());
    assert!(inspect(&pending, &[v2::LockRow { paid: None, ..current[0] }, current[1]]).is_err());
    assert!(inspect(&pending, &[current[0], v2::LockRow { fee: lock.fee + 1, ..current[1] }]).is_err());
}

#[cfg(test)]
fn payout_terms() -> v2::PayoutPolicy {
    let h = Hash64::from_u64_word;
    v2::PayoutPolicy {
        network: h(1),
        genesis: h(2),
        owner: h(3),
        asset: h(4),
        destination: h(5),
        tx_profile: h(33),
        service: h(32),
        escrow: h(31),
        activation_daa: 1,
        max_amount: 100,
        max_lock_fee: 4,
        max_payout_fee: 5,
        max_pending: 2,
        max_rows: 2,
        max_bytes: 8192,
    }
}

#[cfg(test)]
#[test]
fn selected_payment_terms_bind_lock_payment_and_snapshot_without_reusing_an_unpaid_check() {
    let legacy = legacy_terms();
    assert!(selected_terms(&mut None, legacy, Some(17), 13, None, |d| (d == 17).then_some(legacy)).is_err());
    let terms = payout_terms();
    let changed = v2::PayoutPolicy { max_amount: terms.max_amount + 1, ..terms };
    let mut checked = None;
    let mut observed = Vec::new();
    selected_terms(&mut checked, terms, Some(17), 13, None, |at| {
        observed.push(at);
        Some(terms)
    })
    .unwrap();
    assert_eq!(observed, [17, 13]);
    for at in [13, 15, 17] {
        let mut fresh = None;
        let missing = selected_terms(&mut fresh, terms, Some(17), 13, Some(15), |d| (d != at).then_some(terms)).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        assert!(fresh.is_none());
        let different = selected_terms(&mut fresh, terms, Some(17), 13, Some(15), |d| Some(if d == at { changed } else { terms }));
        assert_eq!(different.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(fresh.is_none());
    }
    let paid = selected_terms(&mut checked, terms, Some(17), 13, Some(15), |at| (at != 15).then_some(terms));
    assert_eq!(paid.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(selected_terms(&mut checked, changed, Some(17), 13, None, |_| panic!()).is_err());
    // The exact tip terms were already matched in this inventory.
    selected_terms(&mut checked, terms, Some(17), 13, Some(17), |at| {
        assert_eq!(at, 13);
        Some(terms)
    })
    .unwrap();
}

#[cfg(test)]
#[test]
fn displaced_export_still_needs_the_selected_contract_when_no_new_reservation_was_added() {
    let (lock, receipt) = payout_fixture();
    let policy = payout_terms();
    let cut = PaymentCut::at(lock.block, Hash64::from_u64_word(25));
    let paid = v2::LockRow { request: v2::Request { policy: policy.id(), ..lock.request }, paid: Some(receipt), ..lock };
    let totals = ReplayTotals::default().with_event(&lock).unwrap().with_event(&paid).unwrap();
    let join = Joined {
        drain: vec![],
        daa: receipt.daa,
        locks: None,
        payouts: Some(policy),
        rows: Observed { locks: vec![], payouts: vec![paid], totals: Balances { payouts: totals, ..Balances::default() } },
    };
    let retained = BTreeSet::from([lock.block]);
    let wait = join.check_detached(&retained, cut, |_| panic!(), |_| None).unwrap_err();
    assert_eq!(wait.kind(), io::ErrorKind::WouldBlock);
    let checked = join
        .check_detached(
            &retained,
            cut,
            |_| panic!(),
            |at| {
                assert_eq!(at, cut.daa);
                Some(policy)
            },
        )
        .unwrap();
    assert_eq!(checked, (join.rows.totals, policy.max_pending));
}

#[cfg(test)]
#[test]
fn detached_reservations_recheck_shared_fee_inputs_and_wait_for_the_exact_original_policy() {
    use kaspa_consensus_core::tx::TransactionOutpoint;
    let h = Hash64::from_u64_word;
    let cut = PaymentCut::at(h(20), h(30));
    let policy = payout_terms();
    let mut shared = payout_fixture().0;
    shared.request.policy = policy.id();
    shared.request.source = v2::Request::source_id(&TransactionOutpoint::new(shared.source_tx, shared.source_index));
    let later = v2::LockRow {
        request: v2::Request {
            nonce: 2,
            source: v2::Request::source_id(&TransactionOutpoint::new(shared.intent_tx, 1)),
            ..shared.request
        },
        source_tx: shared.intent_tx,
        source_index: 1,
        fee_tx: h(41),
        intent_tx: h(40),
        block: cut.block,
        daa: cut.daa,
        ..shared
    };
    let selected = BTreeSet::from([shared.block]);
    let mut join = Joined {
        drain: vec![],
        daa: shared.daa,
        locks: None,
        payouts: Some(policy),
        rows: Observed {
            locks: vec![],
            payouts: vec![later, shared],
            totals: Balances { payouts: ReplayTotals::default().with_event(&shared).unwrap(), ..Balances::default() },
        },
    };
    let inspect = |join: &Joined| join.check_detached(&selected, cut, |_| panic!(), |_| Some(policy));
    let missing = join.check_detached(&selected, cut, |_| panic!(), |_| None).unwrap_err();
    assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
    join.payouts = Some(v2::PayoutPolicy { max_amount: 101, ..policy });
    assert_eq!(inspect(&join).unwrap_err().kind(), io::ErrorKind::InvalidData);
    join.payouts = Some(policy);
    let (restored, limit) = inspect(&join).unwrap();
    assert_eq!(limit, policy.max_pending);
    let restored = restored.payouts;
    assert_eq!((restored.pending(), restored.held(), restored.paid(), restored.fees()), (2, 200, 0, 4));
    for changed in [
        v2::LockRow { fee_tx: shared.fee_tx, ..later },
        v2::LockRow { intent_tx: shared.intent_tx, ..later },
        v2::LockRow { request: v2::Request { nonce: shared.request.nonce, ..later.request }, ..later },
        v2::LockRow { source_index: 0, ..later },
        v2::LockRow { daa: cut.daa - 1, ..later },
    ] {
        join.rows.payouts[0] = changed;
        assert!(inspect(&join).is_err());
    }
    join.rows.payouts[0] = later;
    join.rows.totals.payouts = ReplayTotals::default();
    assert!(inspect(&join).is_err());
    join.payouts = None;
    join.daa -= 1;
    for missing in [None, Some(v2::PayoutPolicy { max_amount: 101, ..policy })] {
        let err = join.check_detached(&BTreeSet::new(), cut, |_| panic!(), |_| missing).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    }
    let mut reads = Vec::new();
    join.check_detached(
        &BTreeSet::new(),
        cut,
        |_| panic!(),
        |at| {
            reads.push(at);
            Some(policy)
        },
    )
    .unwrap();
    reads.sort_unstable();
    assert_eq!(reads, [shared.daa, cut.daa]);
}

#[cfg(test)]
fn legacy_terms() -> v1::LockPolicy {
    let h = Hash64::from_u64_word;
    v1::LockPolicy {
        network: h(1),
        genesis: h(2),
        asset: h(4),
        destination: h(5),
        tx_profile: h(33),
        service: h(32),
        escrow: h(31),
        activation_daa: 1,
        max_amount: 100,
        max_pending: 2,
        max_rows: 2,
        max_bytes: 8192,
    }
}

#[cfg(test)]
#[test]
fn detached_holds_require_active_terms_at_each_acceptance_and_the_original_export() {
    let h = Hash64::from_u64_word;
    let cut = PaymentCut::at(h(20), h(30));
    let policy = legacy_terms();
    let mut first = legacy_fixture(payout_fixture().0);
    first.request.policy = policy.id();
    let next = v1::LockRow {
        request: v1::Request { nonce: 2, source: h(81), ..first.request },
        source_tx: h(82),
        intent_tx: h(83),
        block: h(29),
        daa: first.daa + 1,
    };
    let mut join = Joined {
        drain: vec![],
        daa: first.daa - 1,
        locks: None,
        payouts: None,
        rows: Observed { locks: vec![next, first], payouts: vec![], totals: Balances::default() },
    };
    let selected = BTreeSet::new();
    for missing in [first.daa, next.daa, cut.daa] {
        let err = join.check_detached(&selected, cut, |at| (at != missing).then_some(policy), |_| panic!()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    }
    let (totals, limit) = join.check_detached(&selected, cut, |_| Some(policy), |_| panic!()).unwrap();
    assert_eq!(limit, 0);
    assert_eq!((totals.legacy.pending(), totals.legacy.held()), (2, 200));
    join.rows.locks[0].daa = first.daa;
    let mut reads = Vec::new();
    join.check_detached(
        &selected,
        cut,
        |at| {
            reads.push(at);
            Some(policy)
        },
        |_| panic!(),
    )
    .unwrap();
    reads.sort_unstable();
    assert_eq!(reads, [first.daa, cut.daa]);
}

#[cfg(test)]
#[test]
fn detached_legacy_source_uses_the_retained_commitment_without_guessing_an_index() {
    use kaspa_consensus_core::tx::TransactionOutpoint;
    let h = Hash64::from_u64_word;
    let cut = PaymentCut::at(h(20), h(30));
    let policy = legacy_terms();
    let mut shared = legacy_fixture(payout_fixture().0);
    shared.request.policy = policy.id();
    let mut later = v1::LockRow {
        request: v1::Request { nonce: 2, ..shared.request },
        source_tx: shared.intent_tx,
        intent_tx: h(40),
        block: cut.block,
        daa: cut.daa,
    };
    let selected = BTreeSet::from([shared.block]);
    for index in [0, 1, 2] {
        later.request.source = v1::Request::source_id(&TransactionOutpoint::new(shared.intent_tx, index));
        let mut join = Joined {
            drain: vec![],
            daa: shared.daa,
            locks: Some(policy),
            payouts: None,
            rows: Observed {
                locks: vec![later, shared],
                payouts: vec![],
                totals: Balances { legacy: ReplayHolds::default().with_lock(&shared).unwrap(), ..Balances::default() },
            },
        };
        let check = |join: &Joined| join.check_detached(&selected, cut, |_| Some(policy), |_| panic!());
        assert_eq!(check(&join).is_ok(), index == 1);
        if index == 1 {
            let err = join.check_detached(&selected, cut, |_| None, |_| panic!()).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
            let (received, _) = check(&join).unwrap();
            assert_eq!((received.legacy.pending(), received.legacy.held()), (2, 200));
            join.rows.totals.legacy = ReplayHolds::default();
            assert!(check(&join).is_err());
        }
    }
}

#[cfg(test)]
#[test]
fn displaced_payments_require_the_complete_selected_parent_queue_even_with_no_shared_edges() {
    struct Absent;
    impl ConsensusApi for Absent {
        fn palw_tb1_read_schedule_state(
            &self,
            tip: Hash64,
            block: Hash64,
            _: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
        ) -> io::Result<()> {
            assert_eq!((tip, block), (Hash64::from_u64_word(1), Hash64::from_u64_word(2)));
            Ok(())
        }
    }
    let h = Hash64::from_u64_word;
    let cut = Publication { tip: h(1), generation: 2, import_epoch: 3 };
    let parent = h(2);
    let inventory = External { locks: &[], payouts: &[] };
    let unopened = selected_parent(
        &kaspa_consensus_core::config::params::MAINNET_PARAMS,
        Reader::Online(&Absent),
        cut,
        parent,
        inventory,
        &BTreeSet::new(),
    );
    assert_eq!(unopened.err().unwrap().kind(), io::ErrorKind::WouldBlock);
    let queue: Vec<_> = (0..=PALW_V2_MAX_PAYOUTS_PER_BLOCK)
        .map(|i| (h(20 + i as u64), PalwPayoutV2 { payload: h(5), amount: i as u64 + 1 }))
        .collect();
    let prefix = next_drain(queue.iter().copied()).unwrap();
    assert_eq!(prefix.as_slice(), &queue[..PALW_V2_MAX_PAYOUTS_PER_BLOCK]);
    let archived = [Edge { parent, block: h(3), coinbase: h(4), drain: &queue[..prefix.len()] }];
    let compare = |actual: &[(Hash64, PalwPayoutV2)]| displaced_edges(cut, cut, parent, parent, &archived, &[], actual).map(drop);
    compare(&prefix).unwrap();
    assert!(compare(&[]).is_err());
    assert!(compare(&queue).is_err());
    assert!(compare(&prefix[1..]).is_err());
    for change in 0..4 {
        let mut wrong = prefix.clone();
        match change {
            0 => wrong[0].0 = h(6),
            1 => wrong[0].1.amount += 1,
            2 => wrong[0].1.payload = h(7),
            _ => wrong.reverse(),
        }
        assert!(compare(&wrong).is_err());
    }
    let empty = [Edge { drain: &[], ..archived[0] }];
    assert!(displaced_edges(cut, cut, parent, parent, &empty, &[], &[]).is_ok());
    assert!(displaced_edges(cut, cut, parent, parent, &empty, &[], &prefix).is_err());
    // Later archived blocks may use the same key again, but the original
    // prefix within any one block is strictly ordered and bounded.
    let tail = |rows: &[(Hash64, PalwPayoutV2)]| {
        let path = [archived[0], Edge { parent: h(3), block: h(8), coinbase: h(9), drain: rows }];
        check(parent, h(8), &path, |_| Ok(()))
    };
    tail(&prefix).unwrap();
    assert!(tail(&queue).is_err());
    assert!(tail(&[prefix[0], prefix[0]]).is_err());
    assert!(tail(&[prefix[1], prefix[0]]).is_err());
}

#[cfg(test)]
#[test]
fn detached_export_replays_shared_native_drains_and_empty_edges_without_external_locks() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path()).manifest;
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: h(3), ..old };
    let cut = Publication { tip: h(9), generation: 5, import_epoch: 6 };
    let drain = [(h(7), PalwPayoutV2 { payload: h(8), amount: 9 })];
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(10), drain: &[] },
        Edge { parent: target.block, block: h(4), coinbase: h(11), drain: &drain },
        Edge { parent: h(4), block: h(5), coinbase: h(12), drain: &[] },
        Edge { parent: h(5), block: h(6), coinbase: h(13), drain: &drain },
        Edge { parent: h(6), block: h(7), coinbase: h(14), drain: &[] },
    ];
    let empty = External { locks: &[], payouts: &[] };
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: target.digest().unwrap(),
            record_sha256: "review",
            generation_sha256: "export",
            commitment: h(20),
        },
        verifier: Some(|old, _, _, history, _, _, _| {
            assert_eq!(history.prior, v2::Prefix { block: old.block, root: Hash64::from_u64_word(16) });
            Ok(Hash64::from_u64_word(20))
        }),
        payments: &edges,
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((h(7), empty)),
    };
    let replay = |changed| {
        let mut visited = Vec::new();
        let mut native = Vec::new();
        let prefix = opening.read_displaced_prefix(
            old,
            target,
            PaymentCut::at(target.block, h(7)),
            |edge| {
                read_edge(cut, edge, |tip, block| {
                    assert_ne!(block, h(6));
                    assert_ne!(block, h(7));
                    visited.push(block);
                    let mut row = Gc2ReviewedPaymentEdgeV3 {
                        tip,
                        generation: cut.generation,
                        parent: edge.parent,
                        block,
                        coinbase: edge.coinbase,
                        drain: edge.drain.to_vec(),
                    };
                    if block == changed {
                        if block == h(4) {
                            row.drain.clear();
                        } else {
                            row.coinbase = h(40);
                        }
                    }
                    Ok(row)
                })
                .map(|row| native.push(row))
            },
            |block| Ok(block == h(4) || block == h(5)),
        )?;
        let Inherited::Displaced { through, .. } = prefix else { panic!() };
        let parent = next_drain(drain.iter().copied())?;
        let actual = displaced_edges(cut, cut, old.block, through, &edges, &native, &parent)?;
        let observed = Opening { payments: &actual, ..opening };
        observed.recompute(old, h(16), target, PaymentCut::at(target.block, h(7)))?;
        let wrong = Opening { key: Binding { commitment: h(30), ..opening.key }, ..observed };
        assert!(wrong.recompute(old, h(16), target, PaymentCut::at(target.block, h(7))).is_err());
        Ok::<_, io::Error>(visited)
    };
    assert_eq!(replay(h(99)).unwrap(), [target.block, h(4), h(5)]);
    for changed in [h(4), h(5)] {
        assert_eq!(replay(changed).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}

#[cfg(test)]
#[test]
fn native_paid_rows_are_owned_and_match_every_original_in_the_reviewed_publication() {
    let h = Hash64::from_u64_word;
    let cut = Publication { tip: h(1), generation: 2, import_epoch: 3 };
    let drain = [(h(7), PalwPayoutV2 { payload: h(8), amount: 9 }), (h(10), PalwPayoutV2 { payload: h(11), amount: 12 })];
    let expected = Edge { parent: h(4), block: h(5), coinbase: h(6), drain: &drain };
    let native = |tip, block| Gc2ReviewedPaymentEdgeV3 {
        tip,
        generation: cut.generation,
        parent: h(4),
        block,
        coinbase: h(6),
        drain: drain.to_vec(),
    };
    let row = read_edge(cut, &expected, |tip, block| Ok(native(tip, block))).unwrap();
    assert_ne!(row.drain.as_ptr(), expected.drain.as_ptr());
    let missing = || read_edge(cut, &expected, |_, _| Err(io::ErrorKind::Unsupported.into()));
    assert_eq!(missing().unwrap_err().kind(), io::ErrorKind::Unsupported);
    for change in 0..9 {
        let result = read_edge(cut, &expected, |tip, block| {
            let mut row = native(tip, block);
            match change {
                0 => row.tip = h(80),
                1 => row.generation += 1,
                2 => row.parent = h(81),
                3 => row.block = h(82),
                4 => row.coinbase = h(83),
                5 => row.drain.reverse(),
                6 => row.drain[1].1.amount += 1,
                7 => row.drain[0].1.payload = h(84),
                _ => row.drain.clear(),
            }
            Ok(row)
        });
        let kind = if change < 2 { io::ErrorKind::WouldBlock } else { io::ErrorKind::InvalidData };
        assert_eq!(result.unwrap_err().kind(), kind);
    }
    let empty = Edge { drain: &[], ..expected };
    read_edge(cut, &empty, |tip, block| Ok(Gc2ReviewedPaymentEdgeV3 { drain: vec![], ..native(tip, block) })).unwrap();
}
