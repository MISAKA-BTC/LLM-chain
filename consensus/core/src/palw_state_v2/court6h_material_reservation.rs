//! Cross-check durable material obligations against their original selected
//! requests. The service cursor records all charged turns, even after an answer.
//! A direct deposit (including a startup probe) has no future turn.
use super::{payments::Postage, *};
use crate::palw_state_v2::qf1_terminal_court::{MATERIAL_PENDING, REQUEST_AT};
use std::collections::BTreeMap;

pub(super) fn batch_end(now: u64, reserved: u64, interval: u64, count: usize) -> Option<u64> {
    let duration = u64::try_from(count).ok()?.checked_mul(interval)?;
    reserved.max(now).checked_add(duration)?.checked_add(1)
}

pub(super) fn valid_clock(clock: &MaterialClock) -> bool {
    if clock.request == Hash64::default() || clock.deadline_ms < clock.accepted_ms {
        return false;
    }
    if clock.deadline_ms == clock.accepted_ms {
        return clock.reply == Some((clock.request, clock.accepted_ms));
    }
    clock.reply.is_none_or(|(block, ms)| block != clock.request && reply_in_window(clock, block, ms))
}

fn request_at(route: &PalwKernelRouteStateV1, clock: &MaterialClock) -> io::Result<u64> {
    let k = [REQUEST_AT.as_slice(), clock.claim.as_byte_slice(), clock.actor.as_byte_slice()].concat();
    let (request, daa): (Hash64, u64) = borsh::from_slice(route.aux.get(&(TABLE, k)).ok_or_else(invalid)?)?;
    (request == clock.request).then_some(daa).ok_or_else(invalid)
}

pub(super) fn check_receipts(route: &PalwKernelRouteStateV1, clock: &MaterialClock) -> io::Result<()> {
    if !valid_clock(clock) {
        return Err(invalid());
    }
    // Both a batched request and a direct deposit have one native receipt.
    // An independent reply carries its own debit. The optional reference fee
    // and the supplier's identity must not be inferred from the request payer.
    let request = Postage::read_at(route, clock.request)?;
    if clock.deadline_ms != clock.accepted_ms {
        request_at(route, clock)?;
        if read::<u64>(route, RESERVED, clock.claim)?.is_none_or(|end| end < clock.deadline_ms) {
            return Err(invalid());
        }
        if let Some((block, _)) = clock.reply {
            Postage::read_at(route, block)?.independent_of(request)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Batch {
    block: Hash64,
    accepted_ms: u64,
    daa: u64,
    count: usize,
}

impl Batch {
    fn add(&mut self, clock: &MaterialClock, daa: u64) -> io::Result<()> {
        if (self.block, self.accepted_ms, self.daa) != (clock.request, clock.accepted_ms, daa)
            || self.count >= crate::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL
        {
            return Err(invalid());
        }
        self.count += 1;
        Ok(())
    }
}

/// Cold path only. Scope memory to one signed Claim. The exact exclusive
/// deadline strictly increases once per accepted batch, independent of actor
/// ordering, response order, shared bytes, or a duplicated payer.
pub(super) fn check_snapshot(route: &PalwKernelRouteStateV1, claim: Hash64, interval: u64) -> io::Result<()> {
    let prefix = key(CASE, claim);
    let mut batches = BTreeMap::new();
    let mut pending = 0u64;
    let mut any = false;
    for ((_, k), raw) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        let clock: MaterialClock = borsh::from_slice(raw)?;
        if clock.claim != claim || *k != case_key(claim, clock.actor) || !valid_clock(&clock) {
            return Err(invalid());
        }
        any = true;
        if clock.reply.is_none() {
            pending = pending.checked_add(1).ok_or_else(invalid)?;
        }
        if clock.deadline_ms == clock.accepted_ms {
            continue;
        }
        let daa = request_at(route, &clock)?;
        let batch =
            batches.entry(clock.deadline_ms).or_insert(Batch { block: clock.request, accepted_ms: clock.accepted_ms, daa, count: 0 });
        batch.add(&clock, daa)?;
    }
    let prefix = key(b"M", claim);
    for ((_, k), _) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        if k.len() == 129 {
            let actor = Hash64::from_bytes(k[65..].try_into().map_err(|_| invalid())?);
            get(route, claim, actor)?.ok_or_else(invalid)?;
        }
    }
    let stored = read::<u64>(route, MATERIAL_PENDING, claim)?;
    if (any || stored.is_some()) && stored != Some(pending) {
        return Err(invalid());
    }
    let mut end = None;
    let mut previous = None;
    let mut requests = std::collections::BTreeSet::new();
    for (deadline, batch) in batches {
        if !requests.insert(batch.block)
            || previous.is_some_and(|(ms, daa)| ms > batch.accepted_ms || daa > batch.daa)
            || batch_end(batch.accepted_ms, end.unwrap_or(batch.accepted_ms), interval, batch.count) != Some(deadline)
        {
            return Err(invalid());
        }
        end = Some(deadline);
        previous = Some((batch.accepted_ms, batch.daa));
    }
    if read::<u64>(route, RESERVED, claim)? != end {
        return Err(invalid());
    }
    Ok(())
}

/// The replay path visits only the changed coordinates. In either direction
/// the journal stores the original forward transition in old/new order.
pub(super) fn check_delta_receipts(route: &PalwKernelRouteStateV1, delta: &PalwStateDeltaV2) -> io::Result<()> {
    check_receipt_entries(route, delta.point.block, &delta.entries)
}

pub(super) fn check_receipt_entries(route: &PalwKernelRouteStateV1, at: Hash64, entries: &[PalwDeltaEntryV2]) -> io::Result<()> {
    let mut batch: Option<(Hash64, u64, u64, usize)> = None;
    let mut cursor = None;
    let mut answer = None;
    let mut direct = None;
    let mut pending_owner = None;
    let mut applied = None;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if k.starts_with(CASE) {
            // The retained clock determines the replay direction even if
            // both optional and mandatory payment rows disappeared together.
            let current = route.aux.get(&(TABLE, k.clone()));
            let connected = current == new.as_ref();
            if !connected && current != old.as_ref() || applied.replace(connected).is_some_and(|previous| previous != connected) {
                return Err(invalid());
            }
            let row: MaterialClock = borsh::from_slice(new.as_ref().ok_or_else(invalid)?)?;
            if old.is_some() {
                if answer.replace((row.claim, row.request)).is_some() || row.reply.map(|(block, _)| block) != Some(at) {
                    return Err(invalid());
                }
            } else {
                if row.request != at {
                    return Err(invalid());
                }
                if row.deadline_ms == row.accepted_ms {
                    if direct.replace(row.claim).is_some() {
                        return Err(invalid());
                    }
                    continue;
                }
                if row.reply.is_some() {
                    return Err(invalid());
                }
                let (claim, accepted, end, count) = batch.get_or_insert((row.claim, row.accepted_ms, row.deadline_ms, 0));
                if (*claim, *accepted, *end) != (row.claim, row.accepted_ms, row.deadline_ms)
                    || *count >= crate::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL
                {
                    return Err(invalid());
                }
                *count += 1;
            }
        } else if old.is_some() && k.len() == 72 && k.starts_with(MATERIAL_PENDING) {
            let claim = Hash64::from_bytes(k[8..].try_into().map_err(|_| invalid())?);
            if route.aux.contains_key(&(TABLE, key(CONTRACT, claim))) && pending_owner.replace(claim).is_some() {
                return Err(invalid());
            }
        } else if let Some(suffix) = k.strip_prefix(RESERVED) {
            let claim = Hash64::from_bytes(suffix.try_into().map_err(|_| invalid())?);
            let before = old.as_ref().map(|v| borsh::from_slice::<u64>(v)).transpose()?;
            let after: u64 = borsh::from_slice(new.as_ref().ok_or_else(invalid)?)?;
            if cursor.replace((claim, before, after)).is_some() {
                return Err(invalid());
            }
        }
    }
    // The native verifier permits only one material carrier per block.
    // The same transition must publish its actual debit and pending change,
    // even when the journal is being verified in the reverse direction.
    let (claim, change) = match (batch, answer, direct) {
        (None, None, None) if cursor.is_none() && pending_owner.is_none() => return Ok(()),
        (None, None, Some(claim)) => (claim, 0),
        (None, Some((claim, _)), None) => (claim, -1),
        (Some((claim, _, _, count)), None, None) => (claim, i64::try_from(count).map_err(|_| invalid())?),
        _ => return Err(invalid()),
    };
    if pending_owner != (change != 0).then_some(claim) {
        return Err(invalid());
    }
    let paid = Postage::from_entries(route, at, entries, applied.ok_or_else(invalid)?)?;
    if let Some((_, request)) = answer {
        if request == at {
            return Err(invalid());
        }
        paid.independent_of(Postage::read_at(route, request)?)?;
    }
    let pending = key(MATERIAL_PENDING, claim);
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if *k == pending {
            let before: u64 = borsh::from_slice(old.as_ref().ok_or_else(invalid)?)?;
            let after: u64 = borsh::from_slice(new.as_ref().ok_or_else(invalid)?)?;
            if before.checked_add_signed(change) != Some(after) {
                return Err(invalid());
            }
        }
    }
    match (batch, cursor) {
        (None, None) => Ok(()),
        (Some((claim, accepted, end, count)), Some((owner, before, after))) if owner == claim && after == end => {
            let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
            let interval = c.court.claim_service_interval_ms().map_err(|_| invalid())?;
            if batch_end(accepted, before.unwrap_or(accepted), interval, count) != Some(end) {
                return Err(invalid());
            }
            Ok(())
        }
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_state_v2::qf1_terminal_court::{MATERIAL_PAYMENT, REFERENCE_PAYMENT},
        palw_tb1::panel_material::MaterialPayment,
        tx::TransactionOutpoint,
    };

    fn id(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn debit(n: u64) -> MaterialPayment {
        MaterialPayment { transaction: id(n), input: TransactionOutpoint::new(id(n + 100), 0), payer: id(99), fee: 1 }
    }
    fn clock(actor: u64, request: u64, accepted_ms: u64, deadline_ms: u64) -> MaterialClock {
        MaterialClock { claim: id(1), actor: id(actor), request: id(request), accepted_ms, deadline_ms, reply: None }
    }
    fn put(route: &mut PalwKernelRouteStateV1, k: Vec<u8>, value: impl BorshSerialize) {
        route.aux.insert((TABLE, k), borsh::to_vec(&value).unwrap());
    }
    fn record(route: &mut PalwKernelRouteStateV1, row: MaterialClock) {
        put(route, case_key(row.claim, row.actor), row);
        if row.deadline_ms > row.accepted_ms {
            put(route, [REQUEST_AT.as_slice(), row.claim.as_byte_slice(), row.actor.as_byte_slice()].concat(), (row.request, 10u64));
        }
    }
    fn empty() -> PalwKernelRouteStateV1 {
        PalwKernelRouteStateV1::new(crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(80), id(81)), None, Default::default())
    }

    #[test]
    fn restart_keeps_one_batch_for_two_coordinates_and_the_late_joiners_own_turn() {
        let mut route = empty();
        let claim = id(1);
        // Deliberately reverse actor and acceptance order. The first reply
        // was late and the other request is still pending.
        let first = MaterialClock { reply: Some((id(22), 500)), ..clock(11, 20, 100, 121) };
        record(&mut route, first);
        record(&mut route, clock(12, 20, 100, 121));
        record(&mut route, clock(3, 21, 110, 132));
        let direct = MaterialClock { reply: Some((id(23), 113)), ..clock(4, 23, 113, 113) };
        record(&mut route, direct);
        put(&mut route, key(MATERIAL_PENDING, claim), 2u64);
        put(&mut route, key(RESERVED, claim), 132u64);
        check_snapshot(&route, claim, 10).unwrap();
        for wrong in [121u64, 131, 133, 500] {
            put(&mut route, key(RESERVED, claim), wrong);
            assert!(check_snapshot(&route, claim, 10).is_err());
        }
        route.aux.remove(&(TABLE, key(RESERVED, claim)));
        assert!(check_snapshot(&route, claim, 10).is_err());
        put(&mut route, key(RESERVED, claim), 132u64);
        put(&mut route, key(MATERIAL_PENDING, claim), 1u64);
        assert!(check_snapshot(&route, claim, 10).is_err());
        put(&mut route, key(MATERIAL_PENDING, claim), 2u64);
        record(&mut route, clock(12, 25, 100, 121));
        assert!(check_snapshot(&route, claim, 10).is_err());
    }

    #[test]
    fn late_reply_requires_its_own_debit_and_original_request() {
        let mut route = empty();
        let row = MaterialClock { reply: Some((id(22), 500)), ..clock(11, 20, 100, 111) };
        record(&mut route, row);
        put(&mut route, key(RESERVED, row.claim), 111u64);
        put(&mut route, key(MATERIAL_PAYMENT, row.request), debit(30));
        assert!(check_receipts(&route, &row).is_err());
        put(&mut route, key(MATERIAL_PAYMENT, id(22)), debit(30));
        assert!(check_receipts(&route, &row).is_err());
        put(&mut route, key(MATERIAL_PAYMENT, id(22)), debit(31));
        check_receipts(&route, &row).unwrap();
        let changed = MaterialClock { request: id(24), ..row };
        put(&mut route, key(MATERIAL_PAYMENT, changed.request), debit(32));
        assert!(check_receipts(&route, &changed).is_err());
    }

    #[test]
    fn direct_deposit_never_fabricates_a_reservation_or_erases_another_duty() {
        let mut route = empty();
        let mut row = clock(11, 20, 100, 100);
        assert!(!valid_clock(&row));
        row.reply = Some((row.request, row.accepted_ms));
        record(&mut route, row);
        put(&mut route, key(MATERIAL_PENDING, row.claim), 0u64);
        check_snapshot(&route, row.claim, 10).unwrap();
        put(&mut route, key(RESERVED, row.claim), 100u64);
        assert!(check_snapshot(&route, row.claim, 10).is_err());
        route.aux.remove(&(TABLE, key(RESERVED, row.claim)));
        put(&mut route, native_key(row.claim, id(91)), vec![1u8]);
        assert!(check_snapshot(&route, row.claim, 10).is_err());
    }

    fn update(k: Vec<u8>, old: Option<Vec<u8>>, new: impl BorshSerialize) -> PalwDeltaEntryV2 {
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new: Some(borsh::to_vec(&new).unwrap()) }
    }
    #[test]
    fn material_fees_preserve_unpaid_job_inputs_and_the_original_supplier_owner() {
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(empty());
        let fees = Postage::new(Some(debit(30)), Some(debit(31))).unwrap();
        fees.check_live(&state, None).unwrap();
        for point in [debit(30).input, debit(31).input] {
            let owner = crate::palw_state_v2::qf1_terminal_court::supplier_input_key(point);
            put(state.kernel_route.as_mut().unwrap(), owner.clone(), id(9));
            assert!(fees.check_live(&state, None).is_err());
            assert!(fees.check_live(&state, Some((id(10), id(4)))).is_err());
            assert!(fees.check_live(&state, Some((id(9), id(4)))).is_err());
            state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, owner));
            let review = [b"MinimalReviewFee/v2/lock/".as_slice(), &borsh::to_vec(&point).unwrap()].concat();
            put(state.kernel_route.as_mut().unwrap(), review.clone(), id(11));
            assert!(fees.check_live(&state, None).is_err());
            assert!(fees.check_live(&state, Some((id(9), id(4)))).is_err());
            state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, review));
            fees.check_live(&state, None).unwrap();
        }
    }

    #[test]
    fn one_batch_debit_covers_its_coordinates_but_cannot_fund_their_reply_references() {
        let mut route = empty();
        let row = MaterialClock { reply: Some((id(22), 501)), ..clock(11, 20, 100, 121) };
        let pending = MaterialClock { actor: id(12), reply: None, ..row };
        record(&mut route, row);
        record(&mut route, pending);
        put(&mut route, key(RESERVED, row.claim), 121u64);
        put(&mut route, key(MATERIAL_PENDING, row.claim), 1u64);
        put(&mut route, key(MATERIAL_PAYMENT, row.request), debit(30));
        put(&mut route, key(REFERENCE_PAYMENT, row.request), debit(31));
        put(&mut route, key(MATERIAL_PAYMENT, id(22)), debit(32));
        check_snapshot(&route, row.claim, 10).unwrap();
        check_receipts(&route, &pending).unwrap();
        check_receipts(&route, &row).unwrap(); // Optional reference absent.
        for prior in [debit(30), debit(31), debit(32)] {
            for reused in
                [MaterialPayment { input: prior.input, ..debit(33) }, MaterialPayment { transaction: prior.transaction, ..debit(33) }]
            {
                put(&mut route, key(REFERENCE_PAYMENT, id(22)), reused);
                assert!(check_receipts(&route, &row).is_err());
            }
        }
        let change = TransactionOutpoint::new(debit(31).transaction, 0);
        put(&mut route, key(REFERENCE_PAYMENT, id(22)), MaterialPayment { input: change, ..debit(33) });
        check_receipts(&route, &row).unwrap();
    }

    #[test]
    fn supplier_prefix_cannot_borrow_the_pending_count_or_debit_from_later_rows() {
        let (mut state, c) = super::super::super::tests::fixture(1_000_000);
        let at = state.last_point().unwrap().block;
        let route = state.kernel_route.as_mut().unwrap();
        let prior = MaterialClock { claim: c.claim, ..clock(10, 20, 100, 111) };
        let reply = MaterialClock { reply: Some((at, 500)), ..prior };
        put(route, key(MATERIAL_PAYMENT, prior.request), debit(30));
        put(route, key(REFERENCE_PAYMENT, prior.request), debit(31));
        let entries = [
            update(case_key(c.claim, prior.actor), Some(borsh::to_vec(&prior).unwrap()), reply),
            update(key(REFERENCE_PAYMENT, at), None, debit(33)),
            update(key(MATERIAL_PAYMENT, at), None, debit(32)),
            update(key(MATERIAL_PENDING, c.claim), Some(borsh::to_vec(&1u64).unwrap()), 0u64),
        ];
        record(route, reply);
        put(route, key(MATERIAL_PAYMENT, at), debit(32));
        put(route, key(REFERENCE_PAYMENT, at), debit(33));
        check_receipt_entries(route, at, &[]).unwrap();
        for end in 1..entries.len() {
            assert!(check_receipt_entries(route, at, &entries[..end]).is_err());
        }
        check_receipt_entries(route, at, &entries).unwrap();
        assert!(check_receipt_entries(route, id(55), &entries).is_err());
    }

    #[test]
    fn undo_and_redo_reopen_the_same_material_reference_against_the_original_request() {
        let (mut state, c) = super::super::super::tests::fixture(1_000_000);
        let point = *state.last_point().unwrap();
        let route = state.kernel_route.as_mut().unwrap();
        let prior = MaterialClock { claim: c.claim, ..clock(10, 20, 100, 111) };
        let reply = MaterialClock { reply: Some((point.block, 500)), ..prior };
        put(route, key(MATERIAL_PAYMENT, prior.request), debit(30));
        put(route, key(REFERENCE_PAYMENT, prior.request), debit(31));
        let material = key(MATERIAL_PAYMENT, point.block);
        let reference = key(REFERENCE_PAYMENT, point.block);
        let mut delta = PalwStateDeltaV2 {
            point,
            entries: vec![
                update(case_key(c.claim, prior.actor), Some(borsh::to_vec(&prior).unwrap()), reply),
                update(key(MATERIAL_PENDING, c.claim), Some(borsh::to_vec(&1u64).unwrap()), 0u64),
                update(reference.clone(), None, debit(33)),
                update(material.clone(), None, debit(32)),
            ],
        };
        record(route, prior);
        check_delta_receipts(route, &delta).unwrap();
        record(route, reply);
        assert!(check_delta_receipts(route, &delta).is_err());
        put(route, material.clone(), debit(32));
        assert!(check_delta_receipts(route, &delta).is_err());
        put(route, reference.clone(), debit(33));
        check_delta_receipts(route, &delta).unwrap();
        put(route, reference.clone(), MaterialPayment { fee: 2, ..debit(33) });
        assert!(check_delta_receipts(route, &delta).is_err());
        record(route, prior);
        put(route, reference.clone(), debit(33));
        assert!(check_delta_receipts(route, &delta).is_err());
        route.aux.remove(&(TABLE, material));
        route.aux.remove(&(TABLE, reference.clone()));
        check_delta_receipts(route, &delta).unwrap();
        for wrong in [debit(30), debit(31), debit(32), MaterialPayment { fee: 0, ..debit(33) }] {
            delta.entries[2] = update(reference.clone(), None, wrong);
            assert!(check_delta_receipts(route, &delta).is_err());
        }
        delta.entries[2] = update(reference.clone(), None, debit(33));
        delta.entries.push(update(reference, None, debit(33)));
        assert!(check_delta_receipts(route, &delta).is_err());
    }

    #[test]
    fn replay_requires_request_cursor_pending_count_and_payment_in_one_journal() {
        let (state, c) = super::super::super::tests::fixture(1_000_000);
        let route = state.kernel_route.as_ref().unwrap();
        let point = *state.last_point().unwrap();
        let interval = c.court.claim_service_interval_ms().unwrap();
        let row = MaterialClock { claim: c.claim, request: point.block, ..clock(11, 20, 100, 101 + interval) };
        let mut delta = PalwStateDeltaV2 {
            point,
            entries: vec![
                update(case_key(row.claim, row.actor), None, row),
                update(key(RESERVED, row.claim), None, row.deadline_ms),
                update(key(MATERIAL_PENDING, row.claim), Some(borsh::to_vec(&0u64).unwrap()), 1u64),
                update(key(MATERIAL_PAYMENT, row.request), None, debit(30)),
            ],
        };
        check_delta_receipts(route, &delta).unwrap();
        for i in 0..delta.entries.len() {
            let entry = delta.entries.remove(i);
            assert!(check_delta_receipts(route, &delta).is_err());
            delta.entries.insert(i, entry);
        }
        delta.entries[1] = update(key(RESERVED, row.claim), None, row.deadline_ms + 1);
        assert!(check_delta_receipts(route, &delta).is_err());
        delta.entries = vec![update(key(MATERIAL_PENDING, row.claim), Some(borsh::to_vec(&1u64).unwrap()), 0u64)];
        assert!(check_delta_receipts(route, &delta).is_err());
    }
    #[test]
    fn replayed_late_reply_decrements_only_the_answered_claim_without_extending_its_turn() {
        let (mut state, c) = super::super::super::tests::fixture(1_000_000);
        let point = *state.last_point().unwrap();
        let prior = MaterialClock { claim: c.claim, ..clock(10, 20, 100, 111) };
        let route = state.kernel_route.as_mut().unwrap();
        put(route, key(MATERIAL_PAYMENT, prior.request), debit(30));
        record(route, prior);
        let reply = MaterialClock { reply: Some((point.block, 500)), ..prior };
        let change = update(case_key(c.claim, prior.actor), Some(borsh::to_vec(&prior).unwrap()), reply);
        let mut delta = PalwStateDeltaV2 {
            point,
            entries: vec![
                change,
                update(key(MATERIAL_PENDING, c.claim), Some(borsh::to_vec(&2u64).unwrap()), 1u64),
                update(key(MATERIAL_PAYMENT, point.block), None, debit(32)),
            ],
        };
        check_delta_receipts(route, &delta).unwrap();
        delta.entries.push(update(key(RESERVED, c.claim), Some(borsh::to_vec(&111u64).unwrap()), 500u64));
        assert!(check_delta_receipts(route, &delta).is_err());
        delta.entries.pop();
        delta.entries[1] = update(key(MATERIAL_PENDING, c.claim), Some(borsh::to_vec(&2u64).unwrap()), 0u64);
        assert!(check_delta_receipts(route, &delta).is_err());
    }
}
