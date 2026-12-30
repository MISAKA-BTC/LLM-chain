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
    if s.digests.len() != s.quote.delivery.len() {
        return Err(invalid());
    }
    projected_growth(s.case, origin, s.bytes, &s.quote, stored, received, receipt)
}

fn projected_growth(
    case: Case,
    origin: Position,
    bytes: u32,
    quote: &court::settlement::Quote,
    stored: u64,
    received: usize,
    receipt: u64,
) -> io::Result<(u64, usize)> {
    let id = case.digest;
    let part = Part { index: 0, payer: id, generation: 0, case, origin, accepted: origin, fee_recipient: id, data: Vec::new() };
    let next = Carrier {
        authenticated_input: None,
        profile: id,
        source_daa: 0,
        at: origin,
        source_block: id,
        tx: id,
        actor: id,
        ordinary: id,
        receiver: id,
        locked: None,
        record: Record::Next { case, generation: 0, index: 0, origin, data: Vec::new() },
    };
    let delivery = (origin, id, 0u64);
    let stride = width(&(part, next, delivery))?;
    let (future, credits) = remaining(bytes, stored, quote.delivery.len(), received, stride)?;
    let storage = storage_rows(bytes, quote.minimum, quote.providers.len())?;
    let credits = credits.checked_add(storage).ok_or_else(invalid)?;

    // The release repeats the full delivery trace. A provider appears in
    // both storage maps, or just in the smaller failed set. No allocation
    // proportional to an unreceived body or provider count is necessary.
    let fee = (id, 0u64);
    let release = upload::Release {
        case,
        slot: 0,
        generation: 0,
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
    let providers = width(&(fee, fee))?.checked_mul(quote.providers.len() as u64).ok_or_else(invalid)?;
    let deliveries = width(&delivery)?.checked_mul(quote.delivery.len() as u64).ok_or_else(invalid)?;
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

// Upper bound for an initially empty book with both publications, C1
// and a failure marker. Only encoded widths are projected. The selected
// writer still produces every position, certificate and receipt itself.
fn publication_frame(
    scope: court::Scope,
    limits: court::Limits,
    a: &court::accepted::Announcement,
    maximum: usize,
) -> io::Result<u64> {
    let id = a.claim;
    let position = (id, 0u32, 0u32, 0u64);
    let pair = width(&(id, position))?;
    let economic = maximum.checked_sub(court::TAG.len()).ok_or_else(invalid)? as u64;
    let first = economic.checked_sub(pair).ok_or_else(invalid)?;
    let header = width(&(id, 0u64, position, id, id, id, id, id, None::<(Hash64, u64)>))?;
    let publication = (id, id, id, id, id, position, position);
    let window = (position, 0u64, 0u64);
    let times = (limits, id, id, id, id, Some(window), Some(window), Some((id, position)), Some(Failure::Inconclusive), 0u64);
    let book = (scope, times, 0u32, 0u32, 0u32, 0u32, 0u32);
    let journal = width(&(&a.lease, publication, Some(publication), book, 2u32, 0u32))?;
    [journal, header, first, header, economic].into_iter().try_fold(0u64, u64::checked_add).ok_or_else(invalid)
}

pub(super) fn check_publications(c: &Contract, a: &court::accepted::Announcement, maximum: usize) -> io::Result<()> {
    let base = publication_frame(c.scope, c.limits, a, maximum)?;
    check_quotes(c.limits, base, &a.lease)
}

fn check_quotes(limits: court::Limits, base: u64, lease: &Lease) -> io::Result<()> {
    check_frame(limits, 0, base, 0, 0)?;
    // At G14 every signed length must fit. Compare each
    // alternative separately against the same empty journal. A later
    // economic publication uses the already reserved tail, not a new slot.
    for (length, quote) in &lease.quotes {
        let (first, tail, payout) = minimum_filing(limits, *length, quote)?;
        check_frame(limits, 0, base.checked_add(first).ok_or_else(invalid)?, tail, payout)?;
    }
    Ok(())
}

fn minimum_filing(limits: court::Limits, bytes: u32, quote: &court::settlement::Quote) -> io::Result<(u64, u64, u64)> {
    let ([payload, _], metadata) = court::accepted::opening_widths(bytes, limits.parts, quote, 1)?;
    let data = bytes.min(limits.parts.chunk_bytes);
    // Fixed-width markers for object_length only. They carry no claim,
    // position, approval or payment and never enter the journal.
    let id = Hash64::default();
    let case = Case {
        violation: upload::Violation {
            genesis: id,
            profile: id,
            version: *court::TAG,
            claim: id,
            original: id,
            kind: 0,
            position: 0,
            layer: 0,
            node: 0,
            lane: 0,
            commitment: id,
        },
        digest: id,
    };
    let origin = Position { block: id, group: 0, order: 0, ms: 0 };
    let window = court::Window { origin, notice_end: 0, resolve_end: 0 };
    let first = projected_first(case, window, metadata as u64, data as usize, payload)?;
    let (tail, credits) = projected_growth(case, origin, bytes, quote, u64::from(data), 1, limits.case_receipt_bytes)?;
    let empty = BTreeMap::new();
    let payout = disburse::reserve(&empty, &empty, credits.checked_add(1).ok_or_else(invalid)?)?;
    Ok((first, tail, payout))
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
    let old = book.slots.get(&s.slot).map(|v| width(&(s.slot, v))).transpose()?.unwrap_or_default();
    projected_first(s.case, w, width(s)?, data, payload)?.checked_sub(old).ok_or_else(invalid)
}

fn projected_first(case: Case, w: court::Window, start: u64, data: usize, payload: usize) -> io::Result<u64> {
    let at = w.origin;
    let id = case.digest;
    let locked = Some((id, 0u64));
    let header = width(&(id, 0u64, at, id, id, id, id, id, locked))?;
    let record = payload.checked_sub(court::TAG.len()).ok_or_else(invalid)? as u64;
    let part = Part { index: 0, payer: id, generation: 0, case, origin: at, accepted: at, fee_recipient: id, data: Vec::new() };
    let entry = width(&(case, (id, at, w, 0u64, 0u64, Status::Uploading, 0u64, 0u64, 1u32, part, None::<Hash64>)))?;
    let slot = upload::Slot { generation: 0, first_second: 0, released: None, case };
    let new = width(&(0u32, slot))?;
    let balance = ServiceBalance { delivery: vec![(at, id, 0)], ..Default::default() };
    // The map lengths already exist. One Spent key and one account are added.
    [header, record, start, entry, data as u64, new, width(&(id, id, balance))?]
        .into_iter()
        .try_fold(0u64, u64::checked_add)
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
    check_frame(c.limits, old, frame, before.checked_add(tail).ok_or_else(invalid)?, payout)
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

    fn both_publications() -> (Journal, u64) {
        use court::{accepted::Announcement, upload::Approval};
        let (mut book, _) = upload::test_filing_prefix();
        let t = book.times.clone();
        let at = t.g14.unwrap().origin;
        let end = t.economic.unwrap().origin;
        let id = t.claim;
        let lease = Lease {
            manifest: t.manifest,
            until_ms: 0,
            retained_until_ms: 0,
            currency: id,
            burn: id,
            providers: vec![id],
            quotes: vec![(20, book.entries.values().next().unwrap().start.quote.clone())],
        };
        book.entries.clear();
        book.slots.clear();
        book.spent.clear();
        book.times.failure = Some(Failure::Inconclusive);
        let first = Announcement { claim: id, original: t.original, g14: id, lease: lease.clone(), economic: None };
        let later = Announcement { economic: Some((t.certified.unwrap().0, at)), ..first.clone() };
        let frame = |a: Announcement, p| Carrier {
            authenticated_input: None,
            profile: id,
            source_daa: 5,
            at: p,
            source_block: id,
            tx: id,
            actor: id,
            ordinary: id,
            receiver: id,
            locked: None,
            record: Record::Publish(
                a,
                vec![Approval { actor: id, signature: vec![0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN] }],
            ),
        };
        let carrier = frame(first.clone(), at);
        let economic = frame(later.clone(), end);
        let n = economic.record.payload().unwrap().len();
        assert!(issuer::check_publication_room(&first, (n - 1) as u32).is_err());
        assert_eq!(issuer::check_publication_room(&first, n as u32).unwrap(), n);
        assert_eq!(issuer::check_publication_room(&later, n as u32).unwrap(), n);
        let g14 = Publication {
            claim: id,
            original: t.original,
            certificate: Hash64::default(),
            manifest: t.manifest,
            lease: t.lease,
            supply_start: at,
            accepted: at,
        };
        let projected = publication_frame(book.scope, t.limits, &first, n).unwrap();
        let j = Journal {
            lease,
            g14,
            economic: Some(Publication { certificate: t.certified.unwrap().0, accepted: end, ..g14 }),
            book,
            accepted: vec![carrier, economic],
            balances: BTreeMap::new(),
        };
        (j, projected)
    }

    #[test]
    fn both_publications_must_fit_before_the_first_approval() {
        let (j, projected) = both_publications();
        assert_eq!(projected, width(&j).unwrap());
    }

    #[test]
    fn new_registration_cannot_reclassify_an_older_publication_fee_on_attach_or_restore() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let h = Hash64::from_u64_word;
        let (mut j, _) = both_publications();
        j.accepted[0].ordinary = h(71);
        j.accepted[1].ordinary = h(72);
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let raw = borsh::to_vec(&borsh::to_vec(&j).unwrap()).unwrap();
        route.aux.insert((TABLE, key(DOCKET, j.book.times.claim)), raw);
        let proposed = |route: &Route, id| carried_checked(route, h(0), h(0), &[], |k| k == id);
        proposed(&route, h(73)).unwrap();
        for n in [71, 72] {
            assert!(proposed(&route, h(n)).is_err());
            let source = (TABLE, key(SOURCE, h(n)));
            route.aux.insert(source.clone(), borsh::to_vec(&h(99)).unwrap());
            assert!(capacity::check_live(&route).is_err());
            route.aux.remove(&source);
            capacity::check_live(&route).unwrap();
        }
    }

    fn first_carrier(book: &Book, case: Case) -> Carrier {
        let entry = &book.entries[&case];
        let first = &entry.parts[0];
        let s = &entry.start;
        let at = entry.origin;
        let id = s.source;
        Carrier {
            authenticated_input: None,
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
        }
    }

    #[test]
    fn foreign_first_is_projected_once_only_for_the_identical_accepted_carrier() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let h = Hash64::from_u64_word;
        let (book, last) = upload::test_filing_prefix();
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let event = first_carrier(&book, last.case);
        let project = |route: &Route, incoming: &[Carrier]| carried(route, h(98), event.at.block, incoming);
        let trial = project(&route, std::slice::from_ref(&event)).unwrap();
        assert_eq!(trial.held.len(), 1);
        assert!(project(&route, &[event.clone(), event.clone()]).is_err());
        let (mut j, _) = both_publications();
        j.book = book;
        j.accepted[0].ordinary = h(71);
        j.accepted[1].ordinary = h(72);
        j.accepted.push(event.clone());
        let raw = borsh::to_vec(&borsh::to_vec(&j).unwrap()).unwrap();
        route.aux.insert((TABLE, key(DOCKET, j.book.times.claim)), raw);
        let selected = project(&route, std::slice::from_ref(&event)).unwrap();
        assert_eq!(selected.held, trial.held);
        assert_eq!(project(&route, &[]).unwrap().held, trial.held);
        let mut changed = event.clone();
        changed.tx = h(94);
        assert!(project(&route, std::slice::from_ref(&changed)).is_err());
        changed.ordinary = h(95);
        // A different carrier cannot share an already held booking even
        // if its id, amounts and whole time interval are byte-identical.
        assert!(project(&route, std::slice::from_ref(&changed)).is_err());
        changed.ordinary = h(71);
        assert!(project(&route, std::slice::from_ref(&changed)).is_err());
        let second = Carrier { at: event.at, ordinary: event.locked.unwrap().0, ..j.accepted[0].clone() };
        assert!(project(&route, &[event.clone(), second]).is_err());
    }

    #[test]
    fn retired_first_output_never_funds_a_later_generation_but_change_can() {
        use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let (book, last) = upload::test_filing_prefix();
        let first = first_carrier(&book, last.case);
        let output = |i| court::accepted::source(TransactionOutpoint::new(first.tx, i)).unwrap();
        let (mut j, _) = both_publications();
        j.accepted[0].ordinary = h(71);
        j.accepted[1].ordinary = h(72);
        j.accepted[1].tx = h(73);
        let next = |ordinary| Carrier { at: first.at, tx: h(90), ordinary, ..j.accepted[0].clone() };
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let project =
            |prior: &[Carrier], events: &[Carrier]| project_carriers(&route, first.claim(), first.at.block, events, prior, |_| false);
        let prefix = std::slice::from_ref(&first);
        assert!(project(prefix, prefix).is_err());
        assert!(project(prefix, &[next(output(0))]).is_err());
        assert!(project(&[], &[next(output(0)), first.clone()]).is_err());
        project(prefix, &[next(output(1))]).unwrap();
        project(&[], &[first.clone(), next(output(1))]).unwrap();
        let change = output(1);
        j.accepted.push(first.clone());
        for retired in [first.ordinary, first.locked.unwrap().0, output(0)] {
            assert!(filing::check_unspent(&j, retired, None).is_err());
            assert!(filing::check_unspent(&j, change, Some(retired)).is_err());
        }
        filing::check_unspent(&j, change, None).unwrap();
        let row = (TABLE, key(DOCKET, j.book.times.claim));
        route.aux.insert(row.clone(), borsh::to_vec(&borsh::to_vec(&j).unwrap()).unwrap());
        let allowed = |route: &Route, id| carried_checked(route, h(98), h(99), &[], |k| k == id);
        assert!(allowed(&route, output(0)).is_err());
        allowed(&route, change).unwrap();
        route.aux.remove(&row);
        allowed(&route, output(0)).unwrap();
    }

    #[test]
    fn original_response_pair_reopens_retired_first_funding_and_keeps_unspent_change() {
        use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let point = |n| TransactionOutpoint::new(h(n), 0);
        let (mut book, last) = upload::test_filing_prefix();
        let source = court::accepted::source(point(101)).unwrap();
        let e = book.entries.get_mut(&last.case).unwrap();
        e.start.source = source;
        e.ordinary_source = court::accepted::source(point(102)).unwrap();
        book.spent = BTreeSet::from([source]);
        let mut first = first_carrier(&book, last.case);
        first.tx = h(103);
        let cut = terminal_position(h(105), last.accepted.ms + 1);
        book.sweep(cut, &[(last.case, BTreeSet::new())].into()).unwrap();
        let (mut journal, _) = both_publications();
        journal.accepted[0].ordinary = court::accepted::source(point(104)).unwrap();
        journal.accepted.push(first);
        journal.balances = money::derive(&book).unwrap();
        assert_eq!(journal.balances[&source].storage[&h(31)], 5);
        journal.book = book;
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let reservation = h(106);
        let row = (TABLE, key(DOCKET, journal.book.times.claim));
        let raw = borsh::to_vec(&borsh::to_vec(&journal).unwrap()).unwrap();
        // A foreign plan alone does not consume the input. Selection of
        // the actual First does. These are retained projections, not a
        // signed grant or a provider performance certificate.
        route.aux.insert((TABLE, key(REGISTER, reservation)), vec![]);
        route.aux.insert((TABLE, key(SOURCE, source)), borsh::to_vec(&h(107)).unwrap());
        let mut state = State::genesis();
        state.kernel_route = Some(route);
        let check = |state: &State, pair| state.gc2_court_response_inputs_v3(reservation, pair);
        let change = TransactionOutpoint::new(h(103), 1);
        check(&state, [point(101), change]).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert(row.clone(), raw.clone());
        for n in 101..=104 {
            for pair in [[point(n), change], [change, point(n)]] {
                assert!(check(&state, pair).is_err());
            }
        }
        check(&state, [point(108), change]).unwrap();
        state.kernel_route.as_mut().unwrap().aux.remove(&row);
        check(&state, [point(101), change]).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert(row.clone(), raw);
        assert!(check(&state, [point(101), change]).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(row, vec![1]);
        assert!(check(&state, [point(108), change]).is_err());
    }

    #[test]
    fn restored_material_debit_distinguishes_closed_deposit_from_change() {
        use crate::tx::TransactionOutpoint;
        let h = Hash64::from_u64_word;
        let (book, last) = upload::test_filing_prefix();
        let first = first_carrier(&book, last.case);
        for index in [0, 1] {
            let mut spent = supply::Spent::default();
            let mut account = court::MaterialAccount::default();
            account.charges.insert(
                h(79),
                court::MaterialCharge {
                    block: h(78),
                    daa: 20,
                    ms: 900,
                    response: false,
                    reference: false,
                    input: TransactionOutpoint::new(first.tx, index),
                    payer: h(30),
                    amount: 2,
                },
            );
            spent.append(&account).unwrap();
            assert_eq!(spent.check(std::slice::from_ref(&first)).is_ok(), index == 1);
        }
    }

    #[test]
    fn same_edge_material_and_new_response_pair_reopen_all_dockets_once_after_selection() {
        use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let (book, last) = upload::test_filing_prefix();
        let first = first_carrier(&book, last.case);
        let (mut journal, _) = both_publications();
        journal.book = book;
        journal.accepted.push(first.clone());
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let row = (TABLE, key(DOCKET, journal.book.times.claim));
        let original = Observed { block: h(50), daa: 32, ms: 900 };
        let paid = Observed { block: h(51), ..original };
        let quiet = Observed { block: h(52), ..original };
        let check = |route: &Route, index, at| {
            let point = TransactionOutpoint::new(first.tx, index);
            let pair = [TransactionOutpoint::new(h(60), 0), point];
            let mut account = court::MaterialAccount::default();
            account.responses = Some(court::ResponseFunding {
                original: pair,
                current: pair,
                payer: h(73),
                maximum: 9,
                remaining: 9,
                supplier_paid: 0,
                third_party_paid: 0,
                held: true,
            });
            account.charges.insert(
                h(75),
                court::MaterialCharge {
                    block: paid.block,
                    daa: paid.daa,
                    ms: paid.ms,
                    response: true,
                    reference: true,
                    input: point,
                    payer: h(73),
                    amount: 2,
                },
            );
            let mut spent = supply::Spent::default();
            spent.edge(&account, at, original).unwrap();
            spent.check_edge(route, at)
        };
        route.aux.insert(row.clone(), borsh::to_vec(&borsh::to_vec(&journal).unwrap()).unwrap());
        for at in [original, paid] {
            assert!(check(&route, 0, at).is_err());
            check(&route, 1, at).unwrap();
        }
        // A lock sharing both clocks does not charge the same inputs again.
        check(&route, 0, quiet).unwrap();
        route.aux.remove(&row);
        check(&route, 0, paid).unwrap();
    }

    #[test]
    fn ordinary_fee_history_needs_every_original_even_when_service_totals_match() {
        use court::accepted::OrdinaryMeter;
        let (book, last) = upload::test_filing_prefix();
        let (mut j, _) = both_publications();
        let first = first_carrier(&book, last.case);
        j.accepted[1].tx = Hash64::from_u64_word(66);
        j.accepted.push(first.clone());
        let mut next = first;
        next.locked = None;
        next.tx = Hash64::from_u64_word(67);
        next.at = last.accepted;
        next.record = Record::Next { case: last.case, generation: last.generation, index: 1, origin: last.origin, data: last.data };
        j.accepted.push(next);
        let records = &j.accepted;
        let mut m = OrdinaryMeter::new(records).unwrap();
        assert!(m.observe(&records[1], 1).is_err());
        assert!(m.observe(&records[0], 0).is_err());
        m.observe(&records[0], 1).unwrap();
        assert!(m.observe(&records[0], 1).is_err());
        assert!(m.finish().is_err());
        let read = |events: &[Carrier]| {
            let mut m = OrdinaryMeter::new(events).unwrap();
            for (event, fee) in events.iter().zip([u64::MAX, 3, 7, 8]) {
                m.observe(event, fee).unwrap();
            }
            assert!(m.observe(&events[3], 8).is_err());
            m.finish().unwrap()
        };
        let fees = read(records);
        assert_eq!(fees.basis.counts, [2, 1, 1]);
        assert_eq!(fees.amounts, [u128::from(u64::MAX) + 3, 7, 8]);
        assert_eq!(fees.total().unwrap(), u128::from(u64::MAX) + 18);
        let mut alternate = records.clone();
        alternate[3].ordinary = Hash64::from_u64_word(102);
        assert_ne!(read(&alternate).basis, fees.basis);
        alternate[3] = records[3].clone();
        alternate.swap(0, 1);
        assert_ne!(read(&alternate).basis, fees.basis);
    }

    #[test]
    fn prospective_first_matches_the_encoded_carrier_book_and_service_rows() {
        let (book, last) = upload::test_filing_prefix();
        let entry = &book.entries[&last.case];
        let first = &entry.parts[0];
        let s = &entry.start;
        let id = s.source;
        let carrier = first_carrier(&book, last.case);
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
    fn lease_storage_accounts_for_first_continuation_terminal_and_all_payment_rows() {
        let (book, last) = upload::test_filing_prefix();
        let entry = &book.entries[&last.case];
        let s = &entry.start;
        let limits = book.times.limits;
        let mut first = first_carrier(&book, last.case);
        let Record::First(start, approvals, data) = &mut first.record else { unreachable!() };
        // Minimal case with a single principal and exactly one approval.
        start.claimant = start.payer;
        approvals.push(upload::Approval { actor: start.payer, signature: vec![0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN] });
        let size = data.len();
        let payload = first.record.payload().unwrap().len();
        let (projected, tail, payout) = minimum_filing(limits, s.bytes, &s.quote).unwrap();
        let mut empty = book.clone();
        empty.slots.clear();
        assert_eq!(projected, first_width(&empty, s, entry.window, size, payload).unwrap());
        let (remaining, credits) = growth(entry, limits.case_receipt_bytes).unwrap();
        assert_eq!(tail, remaining);
        let balances = BTreeMap::new();
        assert_eq!(payout, disburse::reserve(&balances, &balances, credits + 1).unwrap());
        let (j, base) = both_publications();
        let mut exact = limits;
        exact.body_and_undo_bytes = 3 * (base + projected + tail + 4 + 73) + payout;
        check_quotes(exact, base, &j.lease).unwrap();
        exact.body_and_undo_bytes -= 1;
        check_frame(exact, 0, base, 0, 0).unwrap();
        assert!(check_quotes(exact, base, &j.lease).is_err());
        assert!(check_quotes(limits, u64::MAX, &j.lease).is_err());
        let mut short = s.quote.clone();
        short.delivery.pop();
        assert!(minimum_filing(limits, s.bytes, &short).is_err());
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
