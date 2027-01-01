//! Reconcile the physical rows with their *original* rights on an
//! authenticated selected snapshot (also after replaying suffix deltas).
//! This walk has no consensus writes, rate selection or expiry side effects.
use super::*;
mod payments;
mod review;
use crate::palw_bmr1::{duty_pointer, is_duty_pointer, is_lot_row, retirement_index_key};
use crate::palw_bond_budget_v1::PalwBudgetOriginV1;
use crate::palw_state_v2::restore_scratch::Scratch;

const LOT: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("restored BMR1 funding, physical lots or duty reservations differ");
const RIGHT: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("restored Slash or reporter entitlement differs from its verdict");

/// Carriage import already checks the base before replay. Re-run the
/// physical cross-checks at the selected point without changing any rows.
pub(super) fn replayed_reservations(state: &PalwChainStateV2) -> Checked<()> {
    common_tb1::validate_restored_state(state)?;
    let now = state.last_point().map_or(0, |p| p.daa_score);
    crate::palw_native_budget_binding_v1::validate_native_budget_bindings_v1(state, now)?;
    if let Some(book) = state.bond_budget.as_ref() {
        let _scratch = budget_workspace(book).map_err(PalwStateV2Error::NativeResource)?;
        book.check_consistency().map_err(PalwStateV2Error::DeltaMismatch)?;
        state.bond_budget_no_payout_before_final_v1().map_err(PalwStateV2Error::CarriageInconsistent)?;
    }
    Ok(())
}

// The three checks build disjoint temporary indexes one after another.
// Bound peak memory using the same typed node envelopes as native import.
fn budget_workspace(
    book: &crate::palw_bond_budget_v1::PalwBondBudgetStateV1,
) -> Result<Option<NativeDemandLeaseV1>, NativeCoverageV1> {
    use crate::palw_bond_budget_v1::PalwBudgetBondRowV1;
    use crate::palw_native_resource_v1::BTreeNodeEnvelopeV1 as Node;
    use std::collections::BTreeSet;
    let mut material = TirNativeRequestsV1::new();
    let rows = book.material_income.len() as u64;
    material.exact_v1::<Node<Option<Hash64>, BTreeSet<Hash64>>>(rows)?;
    material.exact_v1::<Node<Hash64, BTreeSet<Hash64>>>(rows)?;
    material.exact_v1::<Node<Hash64, ()>>(rows)?;
    material.exact_v1::<Node<Hash64, ()>>(rows)?;
    material.exact_v1::<Node<(u64, Hash64), ()>>(rows)?;
    material.exact_v1::<Node<Hash64, u64>>(rows)?;

    let mut consumer = TirNativeRequestsV1::new();
    consumer.exact_v1::<Node<(u64, Hash64), ()>>(book.consumer_contracts.len() as u64)?;

    let mut budget = TirNativeRequestsV1::new();
    let pending = book.reporter_income.values().filter(|r| r.recipient.is_some() && r.awarded_daa.is_none()).count();
    budget.exact_v1::<Node<PalwBondKeyV2, usize>>(pending as u64)?;
    // Even an inactive claim inserts an empty entry before retain().
    budget.exact_v1::<Node<PalwBondKeyV2, PalwBudgetBondRowV1>>(book.claims.len() as u64)?;
    let holds = book.bonds.values().filter(|r| r.liability_hold_until != 0).count();
    budget.exact_v1::<Node<PalwBondKeyV2, PalwBudgetBondRowV1>>(holds as u64)?;
    let deferred = book.claims.values().filter(|r| r.origin == PalwBudgetOriginV1::DeferredReporterIncome).count();
    budget.exact_v1::<Node<PalwBondKeyV2, usize>>(deferred as u64)?;
    budget.exact_v1::<Node<Hash64, ()>>(deferred as u64)?;
    reserve_native_requests_v1(material.bytes_v1().max(consumer.bytes_v1()).max(budget.bytes_v1()))
}

pub(super) fn check(state: &PalwChainStateV2) -> Checked<()> {
    if let Some(route) = &state.kernel_route {
        reservations(state, route)?;
    }
    disbursements(state)
}

// The keys order a source's physical lots by big-endian opening number.
// Released and retired lots remain in this range with their original owner
// and number. Their debit sequence is independent of the opening number.
fn source_lots(state: &PalwChainStateV2, route: &PalwKernelRouteStateV1, source: Source) -> Checked<u64> {
    let from = (TABLE, lot_key(source.funding, 0));
    let through = (TABLE, lot_key(source.funding, u64::MAX));
    let mut count = 0u64;
    let mut reserved = 0u64;
    let mut qf1 = 0u64;
    let mut panel = 0u64;
    let mut tb1 = 0u64;
    for ((_, key), raw) in route.aux.range(from..=through) {
        if !is_lot_row(TABLE, key) {
            continue;
        }
        let lot: Lot = borsh::from_slice(raw).map_err(|_| LOT)?;
        count = count.checked_add(1).ok_or(LOT)?;
        if lot.owner != source.owner || lot.funding != source.funding || lot.index != count || *key != lot_key(source.funding, count) {
            return Err(LOT);
        }
        reserved = reserved.checked_add(lot.remaining).ok_or(LOT)?;
        let owner = route.duty_lot_owners.get(&(source.funding, count)).copied();
        if lot.held && lot.remaining > 0 && owner.is_none() {
            match lot.purpose {
                Purpose::Tb1Holder => (), // Lease pointer checked below.
                Purpose::Registrant => {
                    let k = crate::palw_state_v2::qf1_terminal_court::key(b'J', &lot.model.as_bytes());
                    if read::<(PalwBondKeyV2, u64)>(state, k)? != Some((source.funding, count)) {
                        return Err(LOT);
                    }
                }
                Purpose::Mining if route.aux.contains_key(&(TABLE, formula::owner(source.funding, count))) => (),
                _ => return Err(LOT),
            }
        }
        if lot.remaining > 0
            && !lot.held
            && lot.liability_until.is_none()
            && (!lot.purpose.subject_to_retirement() || review_hold::scheduled_case(state, lot.model).is_none())
        {
            return Err(LOT);
        }
        if lot.purpose == Purpose::Tb1Holder && lot.held {
            let key = [b"TB1/lot/".as_slice(), lot.model.as_byte_slice()].concat();
            if read::<(PalwBondKeyV2, u64)>(state, key)? != Some((source.funding, count)) || owner.is_some() {
                return Err(LOT);
            }
            tb1 = tb1.checked_add(lot.remaining).ok_or(LOT)?;
        }
        if let Some((tag, claim)) = owner {
            if tag == Duty::CommonService.tag() {
                if lot.model != claim {
                    return Err(LOT);
                }
                tb1 = tb1.checked_add(lot.remaining).ok_or(LOT)?;
            } else if tag == Duty::Gc2G14.tag() || tag == Duty::Gc2GateC.tag() {
                panel = panel.checked_add(lot.remaining).ok_or(LOT)?;
            } else if let Some(role) = [MINER, PANEL, SUPPLIER].into_iter().find(|&r| duty(r).is_ok_and(|d| d.tag() == tag)) {
                let c = read::<Contract>(state, row(role, claim.as_byte_slice()))?.ok_or(LOT)?;
                if c.bond != source.funding
                    || c.index != count
                    || c.model != lot.model
                    || c.operator != lot.owner
                    || c.cap < lot.remaining
                {
                    return Err(LOT);
                }
                qf1 = qf1.checked_add(lot.remaining).ok_or(LOT)?;
            }
        }
    }
    // A prior slash can legitimately leave net collateral below the
    // outstanding face value. Do not release or reprice such liabilities.
    if count != source.sequence
        || reserved != source.reserved
        || qf1 != balance(state, source.funding)?
        || panel != panel_v2::balance(state, source.funding)?
        || tb1 != state.tb1_holder_balance(source.funding)?
        || reserved > 0 && state.bond(&source.funding).is_none()
    {
        return Err(LOT);
    }
    Ok(count)
}

fn decode_funding(bytes: &[u8]) -> Checked<PalwBondKeyV2> {
    if bytes.len() != 68 {
        return Err(LOT);
    }
    Ok(PalwBondKeyV2(crate::tx::TransactionOutpoint::new(
        Hash64::from_bytes(bytes[..64].try_into().map_err(|_| LOT)?),
        u32::from_be_bytes(bytes[64..].try_into().map_err(|_| LOT)?),
    )))
}

fn reservations(state: &PalwChainStateV2, route: &PalwKernelRouteStateV1) -> Checked<()> {
    let qf1_prefix = row(BALANCE, &[]);
    let mut reviews = review::Reviews::default();
    let mut expected = 0u64;
    let mut physical = 0u64;
    let mut duties = 0usize;
    let mut retirements = 0usize;
    for ((table, key), raw) in route.aux.range((TABLE, Vec::new())..).take_while(|((table, _), _)| *table == TABLE) {
        // Table 212 also contains the 65-byte Court proof key F || claim.
        if key.len() == 69 && key.first() == Some(&b'F') {
            let source: Source = borsh::from_slice(raw).map_err(|_| LOT)?;
            if source_key(source.funding) != *key || state.bmr1_source_checked_v1(source.funding)? != Some(source) {
                return Err(LOT);
            }
            expected = expected.checked_add(source_lots(state, route, source)?).ok_or(LOT)?;
        } else if let Some(encoded) = key.strip_prefix(qf1_prefix.as_slice()) {
            let bond: PalwBondKeyV2 = borsh::from_slice(encoded).map_err(|_| LOT)?;
            if state.bmr1_source_checked_v1(bond)?.is_none() || balance(state, bond)? == 0 {
                return Err(LOT);
            }
        } else if let Some(encoded) = key.strip_prefix(crate::palw_state_v2::gc2_panel_v2::HELD) {
            let bond = decode_funding(encoded)?;
            if state.bmr1_source_checked_v1(bond)?.is_none() || panel_v2::balance(state, bond)? == 0 {
                return Err(LOT);
            }
        } else if let Some(encoded) = key.strip_prefix(b"TB1/held/") {
            let bond = decode_funding(encoded)?;
            if state.bmr1_source_checked_v1(bond)?.is_none() || state.tb1_holder_balance(bond)? == 0 {
                return Err(LOT);
            }
        } else if key.len() == 133 && key[0] == b'f' {
            let bond = decode_funding(&key[1..69])?;
            let claim = Hash64::from_bytes(key[69..].try_into().map_err(|_| LOT)?);
            formula::check_restored_price_row(state, bond, claim)?;
        } else if key.len() == 77 && key[0] == b'c' {
            let bond = decode_funding(&key[1..69])?;
            let index = u64::from_be_bytes(key[69..].try_into().map_err(|_| LOT)?);
            let lot = state.bmr1_lot_checked_v1(bond, index)?.ok_or(LOT)?;
            formula::restored_price(state, lot, borsh::from_slice(raw).map_err(|_| LOT)?)?;
        } else if key.len() == 65 && key[0] == b'J' {
            let (bond, index) = borsh::from_slice(raw).map_err(|_| LOT)?;
            let lot = state.bmr1_lot_checked_v1(bond, index)?.ok_or(LOT)?;
            if lot.purpose != Purpose::Registrant || lot.model.as_byte_slice() != &key[1..] {
                return Err(LOT);
            }
        } else if let Some(encoded) = key.strip_prefix(b"TB1/lot/") {
            let (bond, index) = borsh::from_slice(raw).map_err(|_| LOT)?;
            let lot = state.bmr1_lot_checked_v1(bond, index)?.ok_or(LOT)?;
            if !lot.held || lot.purpose != Purpose::Tb1Holder || lot.model.as_byte_slice() != encoded {
                return Err(LOT);
            }
        } else if is_lot_row(*table, key) {
            physical = physical.checked_add(1).ok_or(LOT)?;
            if let Some(index) = retirement_index_key(key, raw).map_err(|_| LOT)? {
                if !route.retirement_lots.contains(&index) {
                    return Err(LOT);
                }
                retirements = retirements.checked_add(1).ok_or(LOT)?;
            }
        } else if is_duty_pointer(*table, key) {
            let ((bond, index), owner) = duty_pointer(key, raw).map_err(|_| LOT)?;
            let lot = state.bmr1_lot_checked_v1(bond, index)?.ok_or(LOT)?;
            let duty = [
                Duty::Executor,
                Duty::PanelSeat,
                Duty::GateCAttestor,
                Duty::Producer,
                Duty::ReceiptRights,
                Duty::Escrow,
                Duty::CommonService,
                Duty::Qf1Miner,
                Duty::Qf1Panel,
                Duty::Qf1Supplier,
                Duty::Gc2G14,
                Duty::Gc2GateC,
            ]
            .into_iter()
            .find(|d| d.tag() == owner.0)
            .ok_or(LOT)?;
            if lot.purpose != duty.purpose()
                || route.duty_lot_owners.get(&(bond, index)) != Some(&owner)
                || route.aux.contains_key(&(TABLE, formula::owner(bond, index)))
            {
                return Err(LOT);
            }
            duties = duties.checked_add(1).ok_or(LOT)?;
        } else {
            reviews.observe(state, route, key, raw)?;
        }
    }
    reviews.finish()?;
    // All source ranges are disjoint. Count the reverse walk as well, so
    // deleting an entire source or retaining a stale reverse edge is fatal.
    if physical != expected || duties != route.duty_lot_owners.len() || retirements != route.retirement_lots.len() {
        return Err(LOT);
    }
    Ok(())
}

fn workspace(error: std::io::Error) -> PalwStateV2Error {
    PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<(PalwBondKeyV2, u64)>(
        "restored Court collected principal",
        &error.to_string(),
    ))
}

fn disbursements(state: &PalwChainStateV2) -> Checked<()> {
    let now = state.last_point().map(|p| p.daa_score);
    let budget = state.bond_budget.as_ref();
    let migrated = budget.is_some_and(|book| book.header.version >= crate::palw_bond_budget_v1::PALW_BOND_BUDGET_STATE_VERSION_V2);
    let mut pending_winners = 0usize;
    let mut pending_rows = 0usize;
    let mut vested_rows = 0usize;
    let mut known_awards = 0u128;
    let mut known_forgone = 0u128;
    let mut pending_sum = 0u128;
    let mut recovered = 0u128;
    let count = state.kernel_route.as_ref().map_or(0, |route| {
        records(route, row(COLLECTION, &[])).count() + records(route, producer::COLLECTION_PREFIX.to_vec()).count()
    });
    let mut debits = Scratch::new(count).map_err(workspace)?;
    for (&id, record) in &state.consumed_offences {
        if record.collected > record.amount || now.is_some_and(|at| record.accepted_daa > at) {
            return Err(RIGHT);
        }
        if record.collected != 0 {
            recovered = recovered.checked_add(u128::from(record.collected)).ok_or(RIGHT)?;
            // Older verdicts could charge several bonds and retain just
            // one accused. Only an audited physical receipt identifies a
            // single source of the full amount.
            if state.qf1_bmr1_recovery(id).is_some() || state.bmr1_court_collection(id).is_some() {
                debits.push((PalwBondKeyV2(record.accused), record.collected)).map_err(workspace)?;
            }
        }
        let queue = palw_reporter_payout_key_v1(&id);
        let award = native_reporter_binding_id_v1(id);
        let pending = state.reward_pending(&id);
        let vested = state.reporter_reward(&id);
        let queued = state.pending_payout(&queue);
        let cash = vested.or(queued);
        let binding = budget.and_then(|book| book.reporter_income.get(&award));
        let legacy = budget.and_then(|book| book.reporter_income.get(&legacy_queue_liability_id_v1(queue)));
        if migrated && binding.is_none() && (pending.is_some_and(|p| p.best.is_some()) || cash.is_some() && legacy.is_none()) {
            return Err(RIGHT);
        }
        if let Some(p) = pending {
            pending_rows = pending_rows.checked_add(1).ok_or(RIGHT)?;
            pending_sum = pending_sum.checked_add(u128::from(p.amount)).ok_or(RIGHT)?;
            if p.amount == 0 || p.amount > record.collected || now.is_some_and(|at| p.reveal_until < at) {
                return Err(RIGHT);
            }
            if let Some(winner) = p.best {
                pending_winners = pending_winners.checked_add(1).ok_or(RIGHT)?;
                if winner.reporter.0 == record.accused {
                    return Err(RIGHT);
                }
                if p.accepts_reveals() {
                    let commit = state.reporter_commitment_of(&winner.commitment, &winner.reporter).ok_or(RIGHT)?;
                    if commit.reporter != winner.reporter
                        || commit.committed_daa != winner.committed_daa
                        || winner.committed_daa >= record.accepted_daa
                    {
                        return Err(RIGHT);
                    }
                }
            }
        }
        if vested.is_some() {
            vested_rows = vested_rows.checked_add(1).ok_or(RIGHT)?;
        }
        if let Some(winner) = binding {
            if winner.maximum == 0
                || winner.maximum > record.collected
                || winner.awarded_daa.is_some_and(|daa| daa < record.accepted_daa || now.is_some_and(|at| daa > at))
            {
                return Err(RIGHT);
            }
        }
        // A legacy queue can remain quarantined for W after physical
        // payment. A native deferred award can have no cash leg at all.
        if legacy.is_some_and(|old| old.paid_daa.is_none() != cash.is_some()) {
            return Err(RIGHT);
        }
        let payable = binding
            .filter(|row| row.awarded_daa.is_some())
            .or(legacy)
            .map(|row| row.maximum)
            .or_else(|| cash.map(|row| row.amount))
            .unwrap_or(0);
        if payable > record.collected || pending.is_some() && payable != 0 {
            return Err(RIGHT);
        }
        // A drained legacy payment may leave only the collection
        // receipt. Count each known award once and keep forfeited finder
        // reserves separate from the burn at conviction.
        let mut awarded = payable;
        if let Some(receipt) = state.qf1_bmr1_recovery(id) {
            if payable != 0 && payable != receipt.awarded {
                return Err(RIGHT);
            }
            awarded = receipt.awarded;
            known_forgone = known_forgone.checked_add(u128::from(receipt.terminal_burn)).ok_or(RIGHT)?;
        }
        known_awards = known_awards.checked_add(u128::from(awarded)).ok_or(RIGHT)?;
        check_disbursement(state, id, payable, cash.map(|p| p.payload), None)?;
    }
    let counters = state.reporter_counters;
    if pending_rows != state.reward_pending.len()
        || vested_rows != state.reporter_rewards.len()
        || known_awards > counters.awarded_sompi
        || known_forgone > counters.forgone_sompi
        || counters
            .awarded_sompi
            .checked_add(counters.forgone_sompi)
            .and_then(|n| n.checked_add(pending_sum))
            .is_none_or(|n| n > recovered)
    {
        return Err(RIGHT);
    }
    for group in debits.sorted().chunk_by(|a, b| a.0 == b.0) {
        let total = group.iter().try_fold(0u64, |n, row| n.checked_add(row.1)).ok_or(RIGHT)?;
        // Older records can predate the collected field. Retirement and
        // other burns add to slashed, so this is a lower bound, not equality.
        if state.bond(&group[0].0).is_some_and(|bond| total > bond.slashed) {
            return Err(RIGHT);
        }
    }
    if let Some(book) = budget {
        // Job and Text can stage an immediate award under another ID.
        // Unawarded named bindings, however, each protect one pending
        // native winner, and must never survive deletion of that offence.
        if migrated
            && pending_winners != book.reporter_income.values().filter(|r| r.recipient.is_some() && r.awarded_daa.is_none()).count()
        {
            return Err(RIGHT);
        }
        for (key, row) in &book.reporter_income {
            if now.is_some_and(|n| {
                row.accepted_daa > n || row.awarded_daa.is_some_and(|at| at > n) || row.paid_daa.is_some_and(|at| at > n)
            }) {
                return Err(RIGHT);
            }
            if let Some(queue) = row.queue
                && (*key != legacy_queue_liability_id_v1(queue)
                    || state
                        .pending_payout(&queue)
                        .is_some_and(|p| row.paid_daa.is_some() || p.payload != row.payload || p.amount != row.maximum))
            {
                return Err(RIGHT);
            }
        }
        for (key, claim) in &book.claims {
            if claim.origin == PalwBudgetOriginV1::DeferredReporterIncome {
                let binding = book.reporter_income.get(key).ok_or(RIGHT)?;
                if binding.recipient != Some(claim.bond)
                    || binding.awarded_daa != Some(claim.accepted_daa)
                    || binding.maximum != claim.reserved.reward_sompi
                    || claim.consumed.reward_sompi > claim.reserved.reward_sompi
                {
                    return Err(RIGHT);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
