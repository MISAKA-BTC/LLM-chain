//! Capacity for an accepted partial upload must not be lent to another
//! generation until release. Count serialized evidence, not just data bytes.
use super::*;

fn width<T: BorshSerialize>(value: &T) -> io::Result<u64> {
    borsh::object_length(value)?.try_into().map_err(|_| invalid())
}

fn remaining(total: u32, stored: u64, count: usize, received: usize, stride: u64) -> io::Result<(u64, usize)> {
    let missing = count.checked_sub(received).ok_or_else(invalid)?;
    let bytes = u64::from(total).checked_sub(stored).ok_or_else(invalid)?;
    if (missing == 0) != (bytes == 0) {
        return Err(invalid());
    }
    // Each payload is retained in both the selected carrier and the book.
    let future = stride.checked_mul(missing as u64).and_then(|n| n.checked_add(bytes.checked_mul(2)?)).ok_or_else(invalid)?;
    Ok((future, missing.checked_add(2).ok_or_else(invalid)?))
}

// Before terminal pricing, no more than one positive storage share per
// signed provider and no more than the fee for all canonical parts.
// A share can eventually credit that provider or go back to the payer.
fn storage_rows(total: u32, minimum: u64, providers: usize) -> io::Result<usize> {
    if total == 0 || minimum == 0 || providers == 0 {
        return Err(invalid());
    }
    let maximum = minimum.checked_mul(u64::from(total).div_ceil(1024)).ok_or_else(invalid)?;
    let count = u64::try_from(providers).map_err(|_| invalid())?;
    maximum.min(count).try_into().map_err(|_| invalid())
}

fn growth(e: &upload::Entry, receipt: u64) -> io::Result<(u64, usize)> {
    growth_at(&e.start, e.origin, e.stored, e.parts.len(), receipt)
}

fn growth_at(s: &upload::Start, origin: Position, stored: u64, received: usize, receipt: u64) -> io::Result<(u64, usize)> {
    let case = s.case;
    let id = s.payer;
    let part =
        Part { index: 0, payer: id, generation: s.generation, case, origin, accepted: origin, fee_recipient: id, data: Vec::new() };
    let next = Carrier {
        profile: id,
        source_daa: 0,
        at: origin,
        source_block: id,
        tx: id,
        actor: id,
        ordinary: id,
        receiver: id,
        locked: None,
        record: Record::Next { case, generation: s.generation, index: 0, origin, data: Vec::new() },
    };
    let delivery = (origin, id, 0u64);
    let stride = width(&(part, next, delivery))?;
    let (future, credits) = remaining(s.bytes, stored, s.digests.len(), received, stride)?;
    let storage = storage_rows(s.bytes, s.quote.minimum, s.quote.providers.len())?;
    let credits = credits.checked_add(storage).ok_or_else(invalid)?;

    // The release repeats the full delivery trace. A provider appears in
    // both storage maps, or just in the smaller failed set. No allocation
    // proportional to an unreceived body or provider count is necessary.
    let fee = (id, 0u64);
    let release = upload::Release {
        case,
        slot: s.slot,
        generation: s.generation,
        accepted: origin,
        status: Status::Dismissed,
        fees: court::settlement::Fees { adjudication: 0, storage: BTreeMap::new(), refund: 0 },
        source: id,
        payer: id,
        refund: id,
        ordinary_source: id,
        occupation: 0,
        delivery: Vec::new(),
        measured_units: 0,
        failed: BTreeSet::new(),
        adjudicator: Some(id),
        ruling: Some(id),
    };
    // Release key/value, resolved violation, slot release, optional supply
    // fault and the two terminal amounts in the service balance. Option
    // discriminants in existing rows are already present.
    let fixed = width(&((case, release), (case.violation, id), id, id, fee, fee))?;
    let providers = width(&(fee, fee))?.checked_mul(s.quote.providers.len() as u64).ok_or_else(invalid)?;
    let deliveries = width(&delivery)?.checked_mul(s.digests.len() as u64).ok_or_else(invalid)?;
    let terminal = fixed.checked_add(providers).and_then(|n| n.checked_add(deliveries)).ok_or_else(invalid)?;
    Ok((future.checked_add(terminal.max(receipt)).ok_or_else(invalid)?, credits))
}

// A pre-C1 filing must not use the last bytes needed to record the
// certificate or the independently signed economic publication. The same
// lease, provider keys and fixed-width signatures are required for both.
fn publication_tail(j: &Journal) -> io::Result<u64> {
    let t = &j.book.times;
    let first = j.accepted.first().ok_or_else(invalid)?;
    let Record::Publish(a, _) = &first.record else { return Err(invalid()) };
    if a.economic.is_some() {
        return Err(invalid());
    }
    let mut tail = if t.failure.is_none() { width(&Failure::Inconclusive)? } else { 0 };
    let pair = width(&(j.g14.certificate, j.g14.supply_start))?;
    if t.certified.is_none() {
        tail = tail.checked_add(pair).ok_or_else(invalid)?;
    }
    if j.economic.is_none() && t.failure.is_none() {
        let window = t.g14.as_ref().ok_or_else(invalid)?;
        for n in [width(first)?, pair, width(&j.g14)?, width(window)?] {
            tail = tail.checked_add(n).ok_or_else(invalid)?;
        }
    }
    Ok(tail)
}

pub(super) fn pending(j: &Journal) -> io::Result<(u64, usize)> {
    let book = &j.book;
    let mut bytes = publication_tail(j)?;
    let mut credits = 0usize;
    for (case, e) in &book.entries {
        if !book.releases.contains_key(case) {
            let (delta, rows) = growth(e, book.times.limits.case_receipt_bytes)?;
            bytes = bytes.checked_add(delta).ok_or_else(invalid)?;
            credits = credits.checked_add(rows).ok_or_else(invalid)?;
        }
    }
    Ok((bytes, credits))
}

// Size only. Use the published position as a fixed-width exemplar. No
// prospective position, fee destination, signature or receipt is created.
fn first_width(book: &Book, s: &upload::Start, w: court::Window, data: usize, payload: usize) -> io::Result<u64> {
    let at = w.origin;
    let id = s.source;
    let locked = Some((id, 0u64));
    let header = width(&(id, 0u64, at, id, id, id, id, id, locked))?;
    let record = payload.checked_sub(court::TAG.len()).ok_or_else(invalid)? as u64;
    let part = Part {
        index: 0,
        payer: s.payer,
        generation: s.generation,
        case: s.case,
        origin: at,
        accepted: at,
        fee_recipient: id,
        data: Vec::new(),
    };
    let entry = width(&(s.case, (s, id, at, w, 0u64, 0u64, Status::Uploading, 0u64, 0u64, 1u32, part, None::<Hash64>)))?;
    let slot = upload::Slot { generation: s.generation, first_second: 0, released: None, case: s.case };
    let old = book.slots.get(&s.slot).map(|v| width(&(s.slot, v))).transpose()?.unwrap_or_default();
    let new = width(&(s.slot, slot))?;
    let balance = ServiceBalance { delivery: vec![(at, id, 0)], ..Default::default() };
    // The map lengths already exist. One Spent key and one account are added.
    [header, record, entry, data as u64, new, width(&(id, id, balance))?]
        .into_iter()
        .try_fold(0u64, u64::checked_add)
        .and_then(|v| v.checked_sub(old))
        .ok_or_else(invalid)
}

pub(super) fn check_first(
    c: &Contract,
    j: &Journal,
    s: &upload::Start,
    w: court::Window,
    data: usize,
    payload: usize,
) -> io::Result<()> {
    let old = width(j)?;
    let frame = old.checked_add(first_width(&j.book, s, w, data, payload)?).ok_or_else(invalid)?;
    let (before, queued) = pending(j)?;
    let (tail, credits) = growth_at(s, w.origin, data as u64, 1, c.limits.case_receipt_bytes)?;
    // Reserve the new part's delivery credit too, before it exists in balances.
    let count = queued.checked_add(credits).and_then(|n| n.checked_add(1)).ok_or_else(invalid)?;
    let payout = disburse::reserve(&j.balances, &j.balances, count)?;
    check_frame(c, old, frame, before.checked_add(tail).ok_or_else(invalid)?, payout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_credit_space_is_bounded_by_signed_recipients_and_canonical_part_fees() {
        assert_eq!(storage_rows(1024, 1, 10).unwrap(), 1);
        assert_eq!(storage_rows(1025, 3, 10).unwrap(), 6);
        assert_eq!(storage_rows(1025, 3, 2).unwrap(), 2);
        assert!(storage_rows(1025, u64::MAX, 1).is_err());
        assert!(storage_rows(1, 1, 0).is_err());
    }

    #[test]
    fn prospective_first_matches_the_encoded_carrier_book_and_service_rows() {
        let (book, last) = upload::test_filing_prefix();
        let entry = &book.entries[&last.case];
        let first = &entry.parts[0];
        let s = &entry.start;
        let at = entry.origin;
        let id = s.source;
        let carrier = Carrier {
            profile: book.scope.profile,
            source_daa: 6,
            at,
            source_block: id,
            tx: id,
            actor: s.payer,
            ordinary: entry.ordinary_source,
            receiver: first.fee_recipient,
            locked: Some((id, s.quote.total().unwrap())),
            record: Record::First(s.clone(), Vec::new(), first.data.clone()),
        };
        let balances = money::derive(&book).unwrap();
        let mut before = book.clone();
        before.spent.clear();
        before.entries.clear();
        before.slots.clear();
        let size = carrier.record.payload().unwrap().len();
        for reused in [false, true] {
            if reused {
                before.slots.insert(s.slot, upload::Slot { released: Some(id), ..book.slots[&s.slot] });
            }
            let proposed = first_width(&before, s, entry.window, first.data.len(), size).unwrap();
            let actual = width(&book).unwrap() - width(&before).unwrap() + width(&carrier).unwrap() + width(&balances).unwrap()
                - width(&BTreeMap::<Hash64, ServiceBalance>::new()).unwrap();
            assert_eq!(proposed, actual);
            assert_eq!(growth_at(s, entry.window.origin, entry.stored, 1, 12).unwrap(), growth(entry, 12).unwrap());
        }
    }

    #[test]
    fn pending_upload_reserves_two_payloads_and_every_remaining_credit_until_release() {
        // Three chunks, the last one short. The two terminal rows remain
        // reserved even when there are no more parts to accept.
        assert_eq!(remaining(25, 10, 3, 1, 700).unwrap(), (1430, 4));
        assert_eq!(remaining(25, 20, 3, 2, 700).unwrap(), (710, 3));
        assert_eq!(remaining(25, 25, 3, 3, 700).unwrap(), (0, 2));
        assert!(remaining(25, 26, 3, 3, 700).is_err());
        assert!(remaining(25, 20, 3, 3, 700).is_err());
        assert!(remaining(25, 25, 3, 4, 700).is_err());
        assert!(remaining(25, 10, 3, 1, u64::MAX).is_err());
    }
}
