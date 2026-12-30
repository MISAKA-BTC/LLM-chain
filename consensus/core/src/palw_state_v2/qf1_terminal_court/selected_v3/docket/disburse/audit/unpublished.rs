//! Without a publication a missing service ledger is meaningful only
//! after rewinding through Original. Keep the selected claim, never a
//! fabricated zero balance or a disposition for non-service assets.
use super::*;
use crate::palw_native_resource_v1::btree_node_envelope_bytes_v1;

// Retain the key after crossing Original. An earlier write to that
// Claim, including an earlier entry of the same delta, is inconsistent.
pub(super) type Claims = BTreeMap<Hash64, Option<Selected>>;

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
