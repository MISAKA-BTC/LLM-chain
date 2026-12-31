//! Fixed native row scans precede all economic snapshot materialization.
//! Every receipt is reachable exactly once from one reservation's cursor.
use super::{
    invalid,
    payment::{self, BudgetCursor, Gc2StagePayment},
    record,
    transfer::{self, StageOpening},
};
use crate::{
    Hash64,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    palw_state_v2::{gc2_shared_calendar::verify_fee_lock, qf1_terminal_court::TABLE},
    tx::TransactionOutpoint,
};
use std::io::{self, Read};

pub(in crate::palw_state_v2) fn scan<R: Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if let Some(row) = super::fee_release::scan(key, frame) {
        return Some(row);
    }
    if let Some(row) = record::scan(key, frame) {
        return Some(row);
    }
    for (prefix, extent) in [(payment::PAID, 64), (payment::CURSOR, 64), (transfer::PENDING, 64), (payment::CHANGE, 68)] {
        let Some(suffix) = key.strip_prefix(prefix) else { continue };
        if suffix.len() != extent {
            return Some(Err(invalid("invalid GC2 economic row key width")));
        }
        return Some(if prefix == payment::PAID {
            Gc2StagePayment::scan_native_wire_v1(frame)
        } else if prefix == payment::CURSOR {
            BudgetCursor::scan_native_wire_v1(frame)
        } else if prefix == transfer::PENDING {
            StageOpening::scan_native_wire_v1(frame)
        } else {
            <(Hash64, u64)>::scan_native_wire_v1(frame)
        });
    }
    None
}

fn hash(bytes: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(bytes.try_into().map_err(|_| invalid("invalid GC2 economic row identifier"))?))
}
fn paid(route: &PalwKernelRouteStateV1, tx: Hash64) -> io::Result<Gc2StagePayment> {
    let raw =
        route.aux.get(&(TABLE, record::key(payment::PAID, tx))).ok_or_else(|| invalid("GC2 payment chain has a missing receipt"))?;
    let p: Gc2StagePayment = borsh::from_slice(raw)?;
    p.validate()?;
    if p.tx != tx {
        return Err(invalid("GC2 paid row differs from its native transaction"));
    }
    Ok(p)
}
pub(super) fn event(route: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<record::PublicationRecord> {
    let raw =
        route.aux.get(&(TABLE, record::key(record::EVENT_PREFIX, id))).ok_or_else(|| invalid("GC2 payment lost its native event"))?;
    let e: record::PublicationRecord = borsh::from_slice(raw)?;
    e.validate()?;
    if e.event != id {
        return Err(invalid("GC2 payment points at a different native event"));
    }
    Ok(e)
}
fn visit_chain(
    route: &PalwKernelRouteStateV1,
    reservation: Hash64,
    cursor: &BudgetCursor,
    mut visit: impl FnMut(Gc2StagePayment) -> io::Result<()>,
) -> io::Result<u64> {
    let mut todo = cursor.units;
    let mut balance = cursor.paid;
    let mut next = cursor.last.ok_or_else(|| invalid("GC2 persisted cursor has no confirmed transaction"))?;
    let head = paid(route, next)?;
    if cursor.last_stage != head.stage || cursor.last_daa != head.source.daa_score {
        return Err(invalid("GC2 cursor changed most recent confirmed stage"));
    }
    let mut later: Option<Gc2StagePayment> = None;
    let mut total = 0u64;
    loop {
        let row = paid(route, next)?;
        let n = &mut todo[row.stage()];
        if row.reservation != reservation
            || *n == 0
            || *n - 1 != row.unit
            || balance < row.fee
            || later.is_some_and(|p| {
                p.profile != row.profile
                    || p.slot != row.slot
                    || p.budget != row.budget
                    || p.stage < row.stage
                    || p.source.blue_score < row.accepted.blue_score
                    || p.source.daa_score < row.accepted.daa_score
            })
        {
            return Err(invalid("GC2 payment predecessor changes stage, budget, order or accumulated value"));
        }
        let e = event(route, row.event)?;
        if e.transaction != row.tx
            || e.reservation != reservation
            || e.profile != row.profile
            || e.slot != row.slot
            || e.point != row.source
            || e.stage != row.stage
        {
            return Err(invalid("GC2 paid receipt changed its source event"));
        }
        visit(row)?;
        *n -= 1;
        balance -= row.fee;
        total += 1;
        if let Some(id) = row.previous {
            next = id;
            later = Some(row);
        } else {
            break;
        }
    }
    if balance != 0 || todo != [0; 7] {
        return Err(invalid("GC2 prior receipts do not reconstruct the original cursor"));
    }
    Ok(total)
}

impl crate::palw_state_v2::PalwChainStateV2 {
    /// A cursor is complete on a validated state: the native debit writer appends once and
    /// the snapshot validator rejects any receipt unreachable from its original budget.
    pub fn visit_shared_vss_payments(
        &self,
        params: &crate::config::params::Params,
        tip: Hash64,
        slot: Hash64,
        terms: &crate::palw_state_v2::gc2_dealer_funding::FundingTerms,
        visit: &mut dyn FnMut(Gc2StagePayment) -> io::Result<()>,
    ) -> io::Result<()> {
        let context =
            self.gc2_publication_context(params, tip, slot)?.ok_or_else(|| super::pending("selected VSS funding unavailable"))?;
        let opening = context.plan_authorization().ok_or_else(|| invalid("VSS payment index lacks signed PLAN3"))?;
        if context.terms() != terms
            || !crate::palw_gc2::shared_court_schedule::is_shared_id_for_profile(context.profile(), terms.capacity_policy)
            || !super::super::gc2_dealer_lifecycle::plan2::uses_conditional_funding(opening.version)
            || !crate::palw_gc2::shared_court_schedule::selected(params, opening.accepted_daa)
        {
            return Err(invalid("VSS payment index differs from the selected shared PLAN3"));
        }
        let route = self.kernel_route.as_ref().ok_or_else(|| super::pending("VSS payment table unavailable"))?;
        let cursor = BudgetCursor::read(self, route, terms.reservation)?;
        if cursor.last.is_none() {
            return Ok(());
        }
        if cursor.units.iter().zip(&context.policy().stage).any(|(used, stage)| *used > stage.units)
            || cursor.units.iter().map(|n| u32::from(*n)).sum::<u32>() > u32::from(crate::palw_gc2::shared_court_schedule::UNIT_LIMIT)
        {
            return Err(invalid("VSS payment cursor exceeds original service units"));
        }
        visit_chain(route, terms.reservation, &cursor, |row| {
            if row.profile != context.profile().id() || row.slot != slot || row.budget != terms.payment_budget {
                return Err(invalid("VSS payment belongs to another funded contract"));
            }
            visit(row)
        })?;
        Ok(())
    }
}

pub(in crate::palw_state_v2) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    record::validate_snapshot(route)?;
    super::fee_release::validate_snapshot(route)?;
    let mut stored = 0u64;
    let mut reached = 0u64;
    for prefix in [payment::PAID, payment::CURSOR, transfer::PENDING, payment::CHANGE] {
        for ((_, key), bytes) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(prefix))
        {
            let suffix = &key[prefix.len()..];
            if prefix == payment::PAID {
                let _ = paid(route, hash(suffix)?)?;
                stored = stored.checked_add(1).ok_or_else(|| invalid("too many GC2 receipts"))?;
            } else if prefix == payment::CURSOR {
                let n = visit_chain(route, hash(suffix)?, &borsh::from_slice(bytes)?, |_| Ok(()))?;
                reached = reached.checked_add(n).ok_or_else(|| invalid("too many GC2 receipt links"))?;
            } else if prefix == transfer::PENDING {
                let reservation = hash(suffix)?;
                let opening: StageOpening = borsh::from_slice(bytes)?;
                opening.check_snapshot(route, reservation)?;
            } else {
                let point: TransactionOutpoint = borsh::from_slice(suffix)?;
                let (budget, _): (Hash64, u64) = borsh::from_slice(bytes)?;
                let row = paid(route, point.transaction_id)?;
                if row.budget != budget {
                    return Err(invalid("GC2 change points to another confirmed budget"));
                }
                verify_fee_lock(route, &point, budget)?;
            }
        }
    }
    if reached != stored {
        return Err(invalid("GC2 paid transaction is unreachable from its unique cursor"));
    }
    for ((_, key), _) in route
        .aux
        .range((TABLE, record::EVENT_PREFIX.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(record::EVENT_PREFIX))
    {
        let e = event(route, hash(&key[record::EVENT_PREFIX.len()..])?)?;
        if route.aux.contains_key(&(TABLE, record::key(payment::PAID, e.transaction))) {
            continue;
        }
        let bytes = route
            .aux
            .get(&(TABLE, record::key(transfer::PENDING, e.reservation)))
            .ok_or_else(|| invalid("GC2 source has neither a provisional nor a paid transfer"))?;
        let opening: StageOpening = borsh::from_slice(bytes)?;
        if !opening.belongs_to(e.event, e.transaction) {
            return Err(invalid("GC2 provisional transfer belongs to another source"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1, palw_state_v2::PalwBlockContextV2};
    use borsh::BorshSerialize;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn point(n: u64) -> PalwBlockContextV2 {
        PalwBlockContextV2 { block: h(n), daa_score: 700, blue_score: n, subsidy: 0 }
    }
    fn put<T: BorshSerialize>(route: &mut PalwKernelRouteStateV1, k: Vec<u8>, v: &T) {
        route.aux.insert((TABLE, k), borsh::to_vec(v).unwrap());
    }
    fn add(route: &mut PalwKernelRouteStateV1, n: u64, previous: Option<Hash64>, unit: u16) -> Gc2StagePayment {
        let e = record::PublicationRecord {
            version: 1,
            profile: h(1),
            slot: h(2),
            reservation: h(3),
            event: h(100 + n),
            point: point(n),
            parent: h(n - 1),
            transaction: h(200 + n),
            marker: h(300 + n),
            stage: 0,
            kind: 0,
            preparation: Default::default(),
            claim: Default::default(),
            close: Default::default(),
            consent: Default::default(),
            batch: Default::default(),
            selection: Default::default(),
            round: h(5),
            qualification: Default::default(),
            first_share_position: 0,
            seed: [0; 32],
        };
        put(route, record::key(record::EVENT_PREFIX, e.event), &e);
        put(route, record::key(record::BLOCK_PREFIX, e.point.block), &e.event);
        let row = Gc2StagePayment {
            version: 3,
            profile: e.profile,
            event: e.event,
            slot: e.slot,
            reservation: e.reservation,
            budget: h(6),
            tx: e.transaction,
            tx_hash: h(400 + n),
            source: e.point,
            accepted: point(n + 1),
            stage: 0,
            unit,
            fee: 3,
            previous,
        };
        put(route, record::key(payment::PAID, row.tx), &row);
        row
    }

    #[test]
    fn gc2_paid_chain_reconstructs_actual_fee_at_repeated_daa_and_rejects_orphans() {
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(90), h(91)), None, Default::default());
        let first = add(&mut route, 31, None, 0);
        let second = add(&mut route, 35, Some(first.tx), 1);
        let cursor = BudgetCursor { last: Some(second.tx), last_stage: 0, last_daa: 700, paid: 6, units: [2, 0, 0, 0, 0, 0, 0] };
        put(&mut route, record::key(payment::CURSOR, h(3)), &cursor);
        assert!(validate_snapshot(&route).is_ok());
        let mut corrupted = cursor;
        corrupted.paid = 7;
        put(&mut route, record::key(payment::CURSOR, h(3)), &corrupted);
        assert!(validate_snapshot(&route).is_err());
        put(&mut route, record::key(payment::CURSOR, h(3)), &cursor);
        for bad in [
            Gc2StagePayment { previous: None, ..second },
            Gc2StagePayment { accepted: second.source, ..second },
            Gc2StagePayment { source: point(34), ..second },
            Gc2StagePayment { fee: 0, ..second },
        ] {
            put(&mut route, record::key(payment::PAID, second.tx), &bad);
            assert!(validate_snapshot(&route).is_err());
        }
        put(&mut route, record::key(payment::PAID, second.tx), &second);
        let orphan = add(&mut route, 38, Some(first.tx), 1);
        assert!(validate_snapshot(&route).is_err());
        route.aux.remove(&(TABLE, record::key(payment::PAID, orphan.tx)));
        assert!(visit_chain(&route, h(3), &cursor, |_| Ok(())).is_ok());
    }
}
