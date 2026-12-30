//! Bind the read-only fee projection to the same journal pair used for
//! attach and pre-undo. A caller's upload step cannot create a deposit,
//! replace a deadline sweep or designate an unresponsive provider.
use super::*;
use upload::{UploadRecord, UploadStep};

pub(super) fn check_dispositions(book: &Book, row: &Selected) -> io::Result<()> {
    // This native carrier profile records Publish, First and Next. None
    // authenticates an obstruction of a particular filing or a failure
    // of an individual storage share. A generic Book can replay such
    // receipts only with its independent evidence owner.
    if book.entries.values().any(|e| e.supply_fault.is_some()) {
        return Err(invalid());
    }
    for release in book.releases.values() {
        if !release.failed.is_empty()
            || release.accepted != judgment_position(release.accepted)
            || release.status == Status::Inconclusive
                && row.locked.map(|at| (at.block, at.ms)) != Some((release.accepted.block, release.accepted.ms))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

// The raw bytes are already owned by the two selected states. Check the
// forward orientation of the delta even when a reader is about to detach.
fn change<'a>(entries: &'a [Entry], claim: Hash64, before: Option<&[u8]>, after: &[u8]) -> io::Result<Option<&'a [Entry]>> {
    let target = key(DOCKET, claim);
    let mut found = None;
    for (i, entry) in entries.iter().enumerate() {
        let Entry::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if *k != target {
            continue;
        }
        if found.is_some() || old.as_deref() != before || new.as_deref() != Some(after) {
            return Err(invalid());
        }
        found = Some(&entries[..i]);
    }
    if found.is_some() == (before == Some(after)) {
        return Err(invalid());
    }
    Ok(found)
}

fn check_records(events: &[Carrier], after: &Book, step: &UploadStep<'_>) -> io::Result<()> {
    let mut supplied = step.records.iter();
    for event in events {
        let (id, index, part) = match &event.record {
            Record::Publish(..) => continue,
            Record::First(start, approvals, _) => {
                let Some(UploadRecord::First(given, part)) = supplied.next() else { return Err(invalid()) };
                let funding = step.funding.get(&start.case).ok_or_else(invalid)?;
                if *given != start || funding.approved != approvals.as_slice() {
                    return Err(invalid());
                }
                (start.case, 0, *part)
            }
            Record::Next { case, index, .. } => {
                let Some(UploadRecord::Next(part)) = supplied.next() else { return Err(invalid()) };
                (*case, *index, *part)
            }
        };
        if part.accepted != event.at || after.entries.get(&id).and_then(|e| e.parts.get(index as usize)) != Some(part) {
            return Err(invalid());
        }
    }
    if supplied.next().is_some() {
        return Err(invalid());
    }
    // Caller evidence must refer to this very sweep. In particular no
    // older generation can supply a failed-storage set for a reused slot.
    for (case, failed) in step.failed_storage {
        let entry = after.entries.get(case).ok_or_else(invalid)?;
        if let Some(r) = after.releases.get(case) {
            if r.accepted != step.sweep || r.failed != *failed {
                return Err(invalid());
            }
        } else if !failed.is_empty() || after.slots.get(&entry.start.slot).is_none_or(|slot| slot.case != *case) {
            return Err(invalid());
        }
    }
    for (case, r) in &after.releases {
        if r.accepted == step.sweep
            && matches!(r.status, Status::Abandoned | Status::Inconclusive)
            && step.failed_storage.get(case) != Some(&r.failed)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(in super::super) fn check_upload_change(
    parent: (&State, Observed, &Book),
    child: (&State, Observed, &Book),
    delta: &PalwStateDeltaV2,
    step: &UploadStep<'_>,
) -> io::Result<()> {
    let (previous_state, previous, before) = parent;
    let (state, now, after) = child;
    let claim = before.times.claim;
    let prior = previous_state.kernel_route.as_ref().ok_or_else(invalid)?;
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let k = (TABLE, key(DOCKET, claim));
    let old = prior.aux.get(&k).map(Vec::as_slice);
    let new = route.aux.get(&k).ok_or_else(invalid)?;
    let prefix = change(&delta.entries, claim, old, new)?;
    if step.sweep != judgment_position(Position { block: now.block, ms: now.ms, group: 0, order: 0 }) {
        return Err(invalid());
    }
    let count = if let Some(raw) = old {
        let saved = decode(raw)?;
        let previous_row = read::<Selected>(prior, CLAIM, claim)?.ok_or_else(invalid)?;
        if &saved.book != before || !saved.covers(previous.ms) {
            return Err(invalid());
        }
        history::check(prior, &previous_row, &saved)?;
        saved.accepted.len()
    } else {
        // No earlier publication, deposit, pending duty or credit.
        let previous_row = read::<Selected>(prior, CLAIM, claim)?.ok_or_else(invalid)?;
        if before.times.g14.is_some()
            || before.times.certified != previous_row.certificate_position()
            || before.times.economic.is_some()
            || before.times.failure.is_some()
            || (before.times.clock != previous.ms && before.times.clock != before.times.limits.exec_ms)
            || !before.entries.is_empty()
            || !before.slots.is_empty()
            || !before.resolved.is_empty()
            || !before.releases.is_empty()
            || !before.spent.is_empty()
        {
            return Err(invalid());
        }
        0
    };
    if let Some(entries) = prefix {
        history::step(state, claim, old, new, previous, now, entries)?;
    }
    let current = decode(new)?;
    let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
    if &current.book != after
        || current.g14 != step.g14
        || current.economic != step.economic
        || !current.covers(now.ms)
        || prefix.is_some() && current.book.times.clock != now.ms
    {
        return Err(invalid());
    }
    history::check(route, &row, &current)?;
    // The parent can pay an earlier delivery on a quiet edge, even if
    // this filing only retains its existing custody balance.
    disburse::check_credit_edge(previous_state, state, delta, &current.balances)?;
    check_records(current.accepted.get(count..).ok_or_else(invalid)?, after, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(book: &Book) -> Selected {
        Selected {
            claim: book.times.claim,
            original: Observed { block: book.times.original, daa: 1, ms: book.times.limits.exec_ms },
            work: Hash64::from_u64_word(42),
            reservation: Hash64::from_u64_word(43),
            g14: None,
            certificate: None,
            adverse: None,
            locked: None,
            missed: None,
        }
    }

    #[test]
    fn selected_certificate_cannot_move_inside_the_accepting_transaction_stream() {
        let (book, _) = upload::test_filing_prefix();
        let mut row = selection(&book);
        assert_eq!(row.certificate_position(), None);
        let (id, at) = book.times.certified.unwrap();
        row.certificate = Some((Observed { block: at.block, daa: 3, ms: at.ms }, id));
        let end = judgment_position(at);
        assert_eq!(row.certificate_position(), Some((id, end)));
        for misplaced in [Position { order: 1, ..end }, Position { group: 1, ..end }, Position { ms: end.ms + 1, ..end }] {
            assert_ne!(row.certificate_position(), Some((id, misplaced)));
        }
    }

    #[test]
    fn quiet_upload_parent_is_valid_only_through_the_last_timely_position() {
        let (before, part) = upload::test_filing_prefix();
        let id = part.case;
        let end = before.entries[&id].next_end;
        let cut = |ms| Position { block: Hash64::from_u64_word(99), ms, group: u32::MAX, order: u32::MAX };
        let row = selection(&before);
        let evidence = BTreeMap::from([(id, BTreeSet::new())]);
        assert!(before.times.clock < end);
        assert!(Journal::covered(&before, end));
        assert!(!Journal::covered(&before, before.times.clock - 1));
        assert!(!Journal::covered(&before, end + 1));

        let mut missed = before.clone();
        missed.sweep(cut(end + 1), &evidence).unwrap();
        assert_eq!(missed.releases[&id].status, Status::Abandoned);
        assert!(Journal::covered(&missed, end + 2));
        check_dispositions(&missed, &row).unwrap();
        missed.releases.get_mut(&id).unwrap().accepted.order -= 1;
        assert!(check_dispositions(&missed, &row).is_err());

        let mut timely = before;
        timely.append(part).unwrap();
        let lock = timely.times.limits.lock_ms;
        let resolve = timely.entries[&id].window.resolve_end;
        assert!(Journal::covered(&timely, resolve));
        assert!(!Journal::covered(&timely, resolve + 1));
        timely.sweep(cut(resolve + 1), &evidence).unwrap();
        assert_eq!(timely.entries[&id].status, Status::NoSlashHold);
        assert!(!Journal::covered(&timely, lock));
        let point = Position { block: Hash64::from_u64_word(100), ..cut(lock) };
        timely.sweep(point, &evidence).unwrap();
        assert!(Journal::covered(&timely, lock));
        assert!(check_dispositions(&timely, &row).is_err());
        let locked = Some(Observed { block: point.block, daa: 3, ms: point.ms });
        check_dispositions(&timely, &Selected { locked, ..row }).unwrap();
    }

    #[test]
    fn a_supplied_fault_digest_cannot_protect_a_native_upload_without_a_selected_receipt() {
        let (mut b, part) = upload::test_filing_prefix();
        let row = selection(&b);
        check_dispositions(&b, &row).unwrap();
        b.record_supply_failure(part.case, part.accepted, Hash64::from_u64_word(55)).unwrap();
        assert!(check_dispositions(&b, &row).is_err());
    }

    #[test]
    fn native_upload_change_rechecks_actual_parts_and_rejects_extra_faults() {
        let h = Hash64::from_u64_word;
        let (mut after, part) = upload::test_filing_prefix();
        after.append(part.clone()).unwrap();
        let event = Carrier {
            authenticated_input: None,
            profile: after.scope.profile,
            source_daa: 2,
            at: part.accepted,
            source_block: h(60),
            tx: h(61),
            actor: part.payer,
            ordinary: h(62),
            receiver: part.fee_recipient,
            locked: None,
            record: Record::Next {
                case: part.case,
                generation: part.generation,
                index: part.index,
                origin: part.origin,
                data: part.data.clone(),
            },
        };
        let g14 = after.times.g14.unwrap().origin;
        let publication = Publication {
            claim: after.times.claim,
            original: after.times.original,
            certificate: Hash64::default(),
            manifest: after.times.manifest,
            lease: after.times.lease,
            accepted: g14,
            supply_start: g14,
        };
        let next = Carrier { at: Position { block: h(88), ..event.at }, ..event.clone() };
        let end = judgment_position(next.at);
        let pair = [event.clone(), next];
        assert!(history::check_first_sweep(&pair, end.ms, end, true).is_err());
        history::check_first_sweep(&pair, end.ms, judgment_position(event.at), true).unwrap();
        history::check_first_sweep(&pair, end.ms, Position { block: h(89), ..end }, false).unwrap();
        assert!(history::check_first_sweep(&pair, end.ms, Position { ms: end.ms + 1, ..end }, false).is_err());
        let frames = [event];
        let funding = BTreeMap::new();
        let evidence = BTreeMap::from([(part.case, BTreeSet::new())]);
        let test = |records: &[UploadRecord<'_>]| {
            let step = UploadStep {
                g14: publication,
                economic: Some(Publication {
                    certificate: after.times.certified.unwrap().0,
                    accepted: after.times.economic.unwrap().origin,
                    ..publication
                }),
                records,
                funding: &funding,
                failed_storage: &evidence,
                sweep: judgment_position(part.accepted),
            };
            check_records(&frames, &after, &step)
        };
        test(&[UploadRecord::Next(&part)]).unwrap();
        assert!(test(&[]).is_err());
        let mut other = part.clone();
        other.fee_recipient = h(90);
        assert!(test(&[UploadRecord::Next(&other)]).is_err());
        let fault = UploadRecord::SupplyFailure { case: part.case, accepted: part.accepted, receipt: h(91) };
        assert!(test(&[UploadRecord::Next(&part), fault]).is_err());
    }

    #[test]
    fn selected_change_preserves_quiet_blocks_and_requires_the_exact_forward_pair() {
        let id = Hash64::from_u64_word;
        let claim = id(7);
        let write = |claim, before: Option<u8>, after: u8| Entry::KernelRouteRow {
            table: TABLE,
            key: key(DOCKET, claim),
            old: before.map(|n| vec![n]),
            new: Some(vec![after]),
        };
        let rows = [write(id(8), None, 2), write(claim, Some(3), 4)];
        assert_eq!(change(&rows, claim, Some(&[3]), &[4]).unwrap().unwrap().len(), 1);
        assert!(change(&rows[..1], claim, Some(&[3]), &[3]).unwrap().is_none());
        assert!(change(&rows[..1], claim, Some(&[3]), &[4]).is_err());
        assert!(change(&rows, claim, Some(&[4]), &[3]).is_err());
        assert!(change(&rows, claim, None, &[4]).is_err());
        assert!(change(&rows, claim, Some(&[3]), &[5]).is_err());
        assert!(change(&[write(claim, Some(3), 3)], claim, Some(&[3]), &[3]).is_err());
        assert!(change(&[rows[1].clone(), rows[1].clone()], claim, Some(&[3]), &[4]).is_err());
        assert!(change(&rows, id(8), None, &[2]).unwrap().unwrap().is_empty());
    }
}
