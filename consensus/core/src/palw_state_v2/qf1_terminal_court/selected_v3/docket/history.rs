//! Rebuild a forward step in the same orientation after redo and before
//! undo. Closed generations keep their original signed Start and deposit.
use super::*;

// The release may have happened on a quiet block with no journaled
// carrier. Only enforce an equal-clock tie when both blocks are ordered
// by the retained stream. Empty steps are checked by selected replay.
pub(super) fn check_first_sweep(accepted: &[Carrier], due: u64, release: Position, has_carrier: bool) -> io::Result<()> {
    let first = accepted.partition_point(|r| r.at.ms < due);
    if accepted
        .get(first)
        .is_some_and(|event| event.at.ms < release.ms || (has_carrier && event.at.ms == release.ms && event.at.block != release.block))
    {
        return Err(invalid());
    }
    Ok(())
}

// The forward fold allows First on the ruling block but rejects it
// afterwards. A tied clock alone does not establish order if the ruling
// had no upload carrier. A replayed carrier in a closed block does.
fn may_open(at: Position, adverse: Observed, closed: &BTreeSet<Hash64>) -> bool {
    if adverse.block == at.block { adverse.ms == at.ms } else { at.ms <= adverse.ms && !closed.contains(&adverse.block) }
}

pub(super) fn check(route: &Route, row: &Selected, j: &Journal) -> io::Result<Contract> {
    let (reg, c) = registration(route, row.reservation)?;
    let auth = court::registration::by_id(c.scope.profile, reg.accepted_daa)?.ok_or_else(invalid)?;
    let root = check_selected(route, row.claim, row)?;
    if j.book.scope != c.scope
        || j.book.times.limits != c.limits
        || j.book.times.lease != c.scope.suppliers
        || j.book.times.original != row.original.block
        || j.book.times.claim != row.claim
        || j.book.times.certified != row.certificate_position()
        || j.economic.is_some() && row.missed.is_some()
        || j.balances != money::derive(&j.book)?
        || borsh::object_length(j)? as u64 > c.limits.body_and_undo_bytes
    {
        return Err(invalid());
    }
    j.lease.check(&c, auth)?;
    j.book.check_snapshot()?;
    selected::check_dispositions(&j.book, row)?;
    ruling::check_disclosure(route, row, j)?;
    for (id, release) in &j.book.releases {
        if let Some(payee) = release.adjudicator {
            let entry = j.book.entries.get(id).ok_or_else(invalid)?;
            entry.check_native_judgment(release.accepted, payee, &release.failed)?;
        }
    }
    // No new credits on reopen. All unfinished uploads must still fit the
    // original signed envelope, including simultaneous terminal releases.
    capacity_for_journal(&c, 0, j, &j.balances)?;
    j.book.times.check_receipts(Some(j.g14), j.economic, j.book.times.failure == Some(Failure::Inconclusive))?;
    let mut seen = BTreeSet::new();
    let mut inputs = BTreeSet::new();
    j.book.check_delivery_carriers(&j.accepted)?;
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
        if let Some(id) = record.retired_deposit_source()?
            && (!inputs.insert(id) || read::<Hash64>(route, SOURCE, id)?.is_some())
        {
            return Err(invalid());
        }
        record.check_native_envelope(auth)?;
        match &record.record {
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
            Record::First(s, approvals, _) => {
                if s.economic && !economic || !announced || row.adverse.is_some_and(|(p, _)| !may_open(at, p, &closed)) {
                    return Err(invalid());
                }
                j.check_source(&c, row, record, root)?;
                let keys = principals(auth, [s.claimant, s.payer])?;
                upload::authorize(&(c.scope, s), &keys, approvals)?;
            }
            Record::Next { .. } => {} // Matched against the exact selected prefix above.
        }
    }
    for (case, release) in &j.book.releases {
        let due = match release.status {
            Status::Abandoned => j.book.entries.get(case).and_then(|e| e.next_end.checked_add(1)).ok_or_else(invalid)?,
            Status::Inconclusive => j.book.times.limits.lock_ms,
            _ => continue,
        };
        let has_carrier = closed.contains(&release.accepted.block) || previous.is_some_and(|p| p.block == release.accepted.block);
        check_first_sweep(&j.accepted, due, release.accepted, has_carrier)?;
    }
    if !announced || economic != j.economic.is_some() {
        return Err(invalid());
    }
    Ok(c)
}
pub(in super::super) fn snapshot(route: &Route, claim: Hash64, raw: &[u8], spent: &mut supply::Spent) -> io::Result<()> {
    let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
    let j = decode(raw)?;
    check(route, &row, &j)?;
    spent.check(&j.accepted)?;
    let mut inputs = BTreeSet::new();
    for event in &j.accepted {
        inputs.insert(event.ordinary);
        inputs.extend(event.retired_deposit_source()?);
    }
    let external = carried_checked(route, claim, Hash64::default(), &[], |id| inputs.contains(&id))?;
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
    let (expected, previous) = plan(Pass::Selected(state, route), &row, (parent, now), prior, events, root)?.ok_or_else(invalid)?;
    ruling::replay(route, &row, &j, now, entries)?;
    if expected != j {
        return Err(invalid());
    }
    disburse::replay_selected(state, &previous, &j.balances, disburse::preceding(entries))
}

#[cfg(test)]
mod generation_tests {
    use super::*;

    #[test]
    fn first_does_not_reopen_after_a_ruling_in_an_earlier_block_at_the_same_time() {
        let h = Hash64::from_u64_word;
        let adverse = Observed { block: h(5), daa: 40, ms: 100 };
        let at = Position { block: h(2), ms: 100, group: 0, order: 1 };
        let mut closed = BTreeSet::new();
        assert!(may_open(at, adverse, &closed));
        assert!(may_open(Position { block: h(5), ..at }, adverse, &closed));
        assert!(!may_open(Position { ms: 101, ..at }, adverse, &closed));
        assert!(!may_open(Position { block: h(5), ms: 99, ..at }, adverse, &closed));
        closed.insert(h(5));
        assert!(!may_open(at, adverse, &closed));
    }
}
