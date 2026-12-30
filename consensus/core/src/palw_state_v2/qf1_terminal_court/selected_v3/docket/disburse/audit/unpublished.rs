//! Without a publication a missing service ledger is meaningful only
//! after rewinding through Original. Keep the selected claim, never a
//! fabricated zero balance or a disposition for non-service assets.
use super::*;
use crate::palw_native_resource_v1::btree_node_envelope_bytes_v1;

// Retain the key after crossing Original. An earlier write to that
// Claim, including an earlier entry of the same delta, is inconsistent.
pub(super) type Claims = BTreeMap<Hash64, Option<Selected>>;

// Match the native Original page size. Charge skipped Claims against the
// same page budget so a long stretch of published rows cannot starve exit.
fn page(
    route: &Route,
    after: Option<Hash64>,
    mut retained: impl FnMut(Hash64) -> io::Result<bool>,
    mut visit: impl FnMut(Selected) -> io::Result<()>,
) -> io::Result<Option<Hash64>> {
    use std::ops::Bound::{Excluded, Included, Unbounded};
    let prefix = [court::TAG.as_slice(), &[CLAIM]].concat();
    let low = after.map_or_else(|| Included((TABLE, prefix.clone())), |id| Excluded((TABLE, key(CLAIM, id))));
    let mut rows = route.aux.range((low, Unbounded)).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)).peekable();
    let mut last = None;
    for ((_, k), raw) in rows.by_ref().take(64) {
        let claim = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?);
        last = Some(claim);
        // A Publish with no First still belongs to the signed docket walk.
        if route.aux.contains_key(&(TABLE, key(DOCKET, claim))) || retained(claim)? {
            continue;
        }
        let row: Selected = borsh::from_slice(raw)?;
        if row.claim != claim {
            return Err(invalid());
        }
        if row.locked.is_some() {
            // The absence of a journal alone never establishes failure.
            row.missed.ok_or_else(invalid)?;
            visit(row)?;
        }
    }
    Ok(if rows.peek().is_some() { last } else { None })
}

impl State {
    /// Discover closed, released Claims outside both the custody page and
    /// the docket index. A candidate still needs its selected incoming
    /// Original edge and every subsequent native payment edge.
    pub fn visit_gc2_post_custody_unpublished_v3(
        &self,
        after: Option<Hash64>,
        mut visit: impl FnMut(Selected, court::Limits) -> io::Result<()>,
    ) -> io::Result<Option<Hash64>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        page(
            route,
            after,
            |claim| self.qf1_material_required_at_tip(claim),
            |row| {
                let selection = self.court_selection_with_commitment(row.claim)?.ok_or_else(invalid)?;
                visit(selection.row, selection.contract.limits)
            },
        )
    }
}

impl CourtPaymentAuditV3 {
    pub fn include_unpublished(&mut self, state: &State, row: Selected, fixed: court::FailureRecord) -> io::Result<()> {
        let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
        if self.requested.is_some_and(|claim| claim != row.claim)
            || self.claims.contains(&row.claim)
            || row.missed != Some((fixed.fixed, fixed.terminal))
            || row.locked != fixed.lock
            || read::<Selected>(route, CLAIM, row.claim)? != Some(row)
            || route.aux.contains_key(&(TABLE, key(DOCKET, row.claim)))
        {
            return Err(invalid());
        }
        let bytes = btree_node_envelope_bytes_v1::<Hash64, Option<Selected>>();
        let bytes = (bytes as u64).checked_add(closing::empty_cut_bytes(fixed)).ok_or_else(invalid)?;
        let held = reserve_native_pending_requests_v1(bytes).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        let contract = state.gc2_court_registration_v3(row.reservation)?.ok_or_else(invalid)?;
        self.closing.retain_unpublished(row, &contract, fixed)?;
        if self.unpublished.insert(row.claim, Some(row)).is_some() {
            return Err(invalid());
        }
        if let Some(lease) = held {
            lease.materialized_v1();
            self.leases.push(lease);
        }
        Ok(())
    }
}

// The native undo cursor authenticates the full delta and parent first.
// Every change must reopen the previous exact row. A jumped deadline
// can install Original, the missed cut and the lock in the same update.
pub(super) fn cross(claims: &mut Claims, claim: Hash64, point: &Point, old: Option<&[u8]>, new: Option<&[u8]>) -> io::Result<()> {
    let Some(slot) = claims.get_mut(&claim) else { return Ok(()) };
    let child = slot.as_ref().ok_or_else(invalid)?;
    if borsh::from_slice::<Selected>(new.ok_or_else(invalid)?)? != *child {
        return Err(invalid());
    }
    let before = old.map(borsh::from_slice::<Selected>).transpose()?;
    for (current, previous) in
        [(child.missed.map(|m| m.0), before.and_then(|p| p.missed).map(|m| m.0)), (child.locked, before.and_then(|p| p.locked))]
    {
        if current == previous {
            continue;
        }
        let at = current.ok_or_else(invalid)?;
        if previous.is_some() || (at.block, at.daa) != (point.block, point.daa_score) {
            return Err(invalid());
        }
        // The reverse walk continues to the pre-Original parent.
        unpublished_cut(child, None, at)?;
    }
    if let Some(parent) = before {
        if (parent.claim, parent.reservation, parent.original, parent.work)
            != (child.claim, child.reservation, child.original, child.work)
            || parent == *child
            || point.block == child.original.block
            || parent.missed.is_some() && parent.missed != child.missed
        {
            return Err(invalid());
        }
        *slot = Some(parent);
    } else {
        if (point.block, point.daa_score) != (child.original.block, child.original.daa) {
            return Err(invalid());
        }
        *slot = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_unpublished_walk_pages_past_dockets_and_retries_the_same_selected_miss() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let h = Hash64::from_u64_word;
        let mut route = Route::new(palw_kernel_route_policy_v1(h(101), h(102)), None, Default::default());
        let at = |n| Observed { block: h(n), daa: n, ms: n * 100 };
        let closed = |id| Selected {
            claim: h(id),
            reservation: h(id + 100),
            work: h(id + 200),
            original: at(110),
            g14: None,
            certificate: None,
            adverse: None,
            missed: Some((at(111), Failure::NotCertified)),
            locked: Some(at(112)),
        };
        // An entire page owned by the docket reader, including Publish
        // without First. Never decode it as an unpublished Claim.
        for i in 1..=64 {
            route.aux.insert((TABLE, key(CLAIM, h(i))), borsh::to_vec(&closed(i)).unwrap());
            route.aux.insert((TABLE, key(DOCKET, h(i))), vec![]);
        }
        let pending = Selected { locked: None, ..closed(66) };
        for row in [closed(65), pending, closed(67)] {
            route.aux.insert((TABLE, key(CLAIM, row.claim)), borsh::to_vec(&row).unwrap());
        }
        let next = page(&route, None, |_| panic!("published"), |_| panic!("duplicate")).unwrap();
        assert_eq!(next, Some(h(64)));
        let retained = |claim| Ok(claim == h(65));
        let missing = page(&route, next, retained, |_| Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        let mut seen = vec![];
        assert_eq!(
            page(&route, next, retained, |row| {
                seen.push(row);
                Ok(())
            })
            .unwrap(),
            None
        );
        assert_eq!(seen, [closed(67)]);
        // Neither a missing signed Publish nor a sibling Claim proves a miss.
        for wrong in [Selected { missed: None, ..closed(67) }, closed(68)] {
            route.aux.insert((TABLE, key(CLAIM, h(67))), borsh::to_vec(&wrong).unwrap());
            assert!(page(&route, next, retained, |_| panic!("unbound release")).is_err());
        }
    }

    #[test]
    fn unpublished_failure_requires_the_selected_miss_and_original_before_closing_the_payment_walk() {
        let h = Hash64::from_u64_word;
        let claim = h(10);
        let at = |n| Observed { block: h(n), daa: n, ms: n * 100 };
        let point = |n| Point { block: h(n), daa_score: n, blue_score: n, subsidy: 0 };
        let start = Selected {
            claim,
            original: at(1),
            work: h(11),
            reservation: h(12),
            g14: None,
            certificate: None,
            adverse: None,
            missed: None,
            locked: None,
        };
        let miss = Selected { missed: Some((at(2), Failure::NotCertified)), ..start };
        let lock = Selected { locked: Some(at(4)), ..miss };
        let row = |old: Option<Selected>, new| Entry::KernelRouteRow {
            table: TABLE,
            key: key(CLAIM, claim),
            old: old.map(|v| borsh::to_vec(&v).unwrap()),
            new: Some(borsh::to_vec(&new).unwrap()),
        };
        let setup = || {
            let mut cash = CourtPaymentAuditV3::default();
            cash.unpublished.insert(claim, Some(lock));
            cash
        };
        let mut incomplete = setup();
        incomplete.rewind(&point(4), &[row(Some(miss), lock)], None).unwrap();
        assert_eq!(incomplete.finish().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let mut audit = setup();
        audit.rewind(&point(4), &[row(Some(miss), lock)], None).unwrap();
        audit.rewind(&point(3), &[], None).unwrap();
        audit.rewind(&point(2), &[row(Some(start), miss)], None).unwrap();
        audit.rewind(&point(1), &[row(None, start)], None).unwrap();
        audit.finish().unwrap();
        assert!(setup().rewind(&point(2), &[row(Some(start), miss)], None).is_err());
        assert!(setup().rewind(&point(3), &[row(Some(miss), lock)], None).is_err());
        let unexplained = Entry::KernelRouteRow { table: TABLE, key: key(DOCKET, claim), old: None, new: Some(vec![]) };
        assert!(setup().rewind(&point(3), std::slice::from_ref(&unexplained), None).is_err());
        let swapped = Selected { missed: Some((at(2), Failure::CertifiedUnsettled)), ..miss };
        assert!(setup().rewind(&point(4), &[row(Some(swapped), lock)], None).is_err());

        // A jumped clock can cross both cuts on the very first write.
        let jumped = Selected { original: at(4), missed: Some((at(4), Failure::NotCertified)), ..lock };
        let mut joined = CourtPaymentAuditV3::default();
        joined.unpublished.insert(claim, Some(jumped));
        joined.rewind(&point(4), &[row(None, jumped)], None).unwrap();
        joined.finish().unwrap();
        let mut conflict = CourtPaymentAuditV3::default();
        conflict.unpublished.insert(claim, Some(jumped));
        assert!(conflict.rewind(&point(4), &[unexplained, row(None, jumped)], None).is_err());
    }
}
