//! Rebuild a forward step in the same orientation after redo and before
//! undo. Closed generations keep their original signed Start and deposit.
use super::*;

pub(super) fn check(route: &Route, row: &Selected, j: &Journal) -> io::Result<()> {
    let (reg, c) = registration(route, row.reservation)?;
    let auth = court::registration::by_id(c.scope.profile, reg.accepted_daa)?.ok_or_else(invalid)?;
    let root = check_selected(route, row.claim, row)?;
    if j.book.scope != c.scope
        || j.book.times.limits != c.limits
        || j.book.times.lease != c.scope.suppliers
        || j.book.times.original != row.original.block
        || j.book.times.claim != row.claim
        || j.book.times.certified.map(|(id, p)| (id, p.block, p.ms)) != row.certificate.map(|(p, id)| (id, p.block, p.ms))
        || j.economic.is_some() && row.missed.is_some()
        || j.balances != money::derive(&j.book)?
        || borsh::object_length(j)? as u64 > c.limits.body_and_undo_bytes
    {
        return Err(invalid());
    }
    j.lease.check(&c)?;
    j.book.check_snapshot()?;
    selected::check_dispositions(&j.book, row)?;
    for (id, release) in &j.book.releases {
        if let Some(payee) = release.adjudicator {
            let last = j.book.entries.get(id).and_then(|e| e.parts.last()).ok_or_else(invalid)?;
            if payee != last.fee_recipient || release.accepted != judgment_position(last.accepted) {
                return Err(invalid());
            }
        }
    }
    // No new credits on reopen. All unfinished uploads must still fit the
    // original signed envelope, including simultaneous terminal releases.
    capacity_for_journal(&c, 0, j, &j.balances)?;
    j.book.times.check_receipts(Some(j.g14), j.economic, j.book.times.failure == Some(Failure::Inconclusive))?;
    let mut seen = BTreeSet::new();
    let mut inputs = BTreeSet::new();
    let mut pieces = BTreeSet::new();
    let mut previous: Option<Position> = None;
    let mut announced = false;
    let mut economic = false;
    let mut closed = BTreeSet::new();
    for record in &j.accepted {
        let at = record.at;
        if let Some(p) = previous {
            if at.block != p.block {
                closed.insert(p.block);
            }
            if p.ms > at.ms
                || closed.contains(&at.block)
                || p.block == at.block && (at.ms != p.ms || (at.group, at.order) <= (p.group, p.order))
            {
                return Err(invalid());
            }
        }
        previous = Some(at);
        if record.profile != c.scope.profile
            || record.source_daa < auth.activation.from_daa
            || !seen.insert(record.tx)
            || !inputs.insert(record.ordinary)
            || record.claim() != row.claim
            || [record.actor, record.ordinary, record.receiver, record.tx, record.source_block, at.block].contains(&Hash64::default())
            || read::<Hash64>(route, SOURCE, record.ordinary)?.is_some()
        {
            return Err(invalid());
        }
        let (id, index, data) = match &record.record {
            Record::Publish(a, _) => {
                if a.lease != j.lease {
                    return Err(invalid());
                }
                let receipt = publication(&c, row, record, auth)?;
                if a.economic.is_some() {
                    if !announced || economic || Some(receipt) != j.economic || receipt.supply_start != j.g14.accepted {
                        return Err(invalid());
                    }
                    economic = true;
                } else {
                    if announced || receipt != j.g14 {
                        return Err(invalid());
                    }
                    announced = true;
                }
                continue;
            }
            Record::First(s, approvals, data) => {
                if s.economic && !economic || !announced {
                    return Err(invalid());
                }
                j.check_source(&c, row, record, root)?;
                let e = j.book.entries.get(&s.case).ok_or_else(invalid)?;
                if e.start != *s || e.ordinary_source != record.ordinary || e.origin != at {
                    return Err(invalid());
                }
                let keys = principals(auth, [s.claimant, s.payer])?;
                upload::authorize(&(c.scope, s), &keys, approvals)?;
                (s.case, 0, data)
            }
            Record::Next { case, generation, index, origin, data } => {
                let e = j.book.entries.get(case).ok_or_else(invalid)?;
                if *index == 0
                    || record.locked.is_some()
                    || e.origin != *origin
                    || e.start.generation != *generation
                    || !pieces.contains(&(*case, *index - 1))
                {
                    return Err(invalid());
                }
                (*case, *index, data)
            }
        };
        let part = j.book.entries.get(&id).and_then(|e| e.parts.get(index as usize)).ok_or_else(invalid)?;
        if !pieces.insert((id, index))
            || part.accepted != at
            || part.payer != record.actor
            || part.fee_recipient != record.receiver
            || part.data != *data
        {
            return Err(invalid());
        }
    }
    let count = j.book.entries.values().try_fold(0usize, |n, e| n.checked_add(e.parts.len())).ok_or_else(invalid)?;
    if !announced || economic != j.economic.is_some() || pieces.len() != count {
        return Err(invalid());
    }
    Ok(())
}
pub(in super::super) fn snapshot(route: &Route, claim: Hash64, raw: &[u8]) -> io::Result<()> {
    let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
    let j = decode(raw)?;
    check(route, &row, &j)?;
    let external = carried(route, claim, Hash64::default(), &[])?;
    capacity::check_selected_upload(route, &j.book, &external, &[], None)
}
pub(in super::super) fn step(
    state: &State,
    claim: Hash64,
    old: Option<&[u8]>,
    new: &[u8],
    parent: Observed,
    now: Observed,
    entries: &[Entry],
) -> io::Result<()> {
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
    let j = decode(new)?;
    let prior = old.map(decode).transpose()?;
    let prefix = prior.as_ref().map_or(&[][..], |p| p.accepted.as_slice());
    let events = j.accepted.strip_prefix(prefix).ok_or_else(invalid)?;
    let root = check_selected(route, claim, &row)?;
    let (expected, previous) = plan(Some(state), route, &row, (parent, now), prior, events, root)?.ok_or_else(invalid)?;
    if expected != j {
        return Err(invalid());
    }
    disburse::replay(&previous, &j.balances, disburse::preceding(entries))
}
