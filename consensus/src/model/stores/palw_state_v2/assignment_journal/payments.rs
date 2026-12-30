//! The native keys order payments by leg, party and little-endian ordinal.
//! Reopen the selected rows in actual journal order, without trusting any
//! receipt count in the incoming stream or retaining a second payment log.
use super::*;
use kaspa_consensus_core::{
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    palw_positive_rows_v2::restore::PositiveAuxRowsV2,
};
use misaka_palw_positive_contract::{
    assignment::rows::{
        AssignmentJournalFrameRow, AssignmentRow, AssignmentSettlementLegV2 as Leg, AssignmentSettlementRow, AssignmentStatusV2,
        AssignmentUseRow,
    },
    rows::AcceptedOrigin,
};

mod joins;
mod services;

type Position = (u64, u32, u32);
fn position(at: AcceptedOrigin) -> Position {
    (at.accepted_blue_score, at.accepted_tx_ordinal, at.event_ordinal)
}

struct Link<'a> {
    at: Position,
    service: bool,
    ordinal: u64,
    key: &'a [u8],
    raw: &'a [u8],
}

fn payment(key: &[u8], raw: &[u8]) -> StoreResult<AssignmentSettlementRow> {
    let NativeRowBody::AssignmentSettlement(row) = decode(key, raw)? else {
        return Err(corrupt("selected settlement key or kind"));
    };
    Ok(row)
}

#[derive(Clone, Copy, Default)]
pub(crate) enum PaymentOrder {
    #[default]
    Export,
    Reopen,
}

#[derive(Default)]
pub(crate) struct Payments<'a> {
    links: Vec<Link<'a>>,
    services: Vec<services::Proof>,
    joins: Option<joins::Walk<'a>>,
    used: Option<AssignmentUseRow>,
    pending_bind: Option<&'a AssignmentRow>,
    // Export starts before any close. A reverse read of a closed
    // Assignment may not see a Join until it has crossed that close.
    after_close: bool,
    close: Option<&'a AssignmentRow>,
    // One decision per unused return, independent of journal walk direction.
    unused_refund: Option<AssignmentSettlementRow>,
    order: PaymentOrder,
    next: usize,
    pub(crate) work: u64,
    pub(crate) heap: u64,
    _lease: Option<NativeDemandLeaseV1>,
}

impl<'a> Payments<'a> {
    #[cfg(test)]
    pub(crate) fn open(
        aux: &'a PositiveAuxRowsV2,
        a: &'a AssignmentRow,
        heap: u64,
        work: u64,
        order: PaymentOrder,
    ) -> StoreResult<Self> {
        Self::index(aux, a, heap, work, order, None)
    }

    fn index(
        aux: &'a PositiveAuxRowsV2,
        a: &'a AssignmentRow,
        heap: u64,
        work: u64,
        order: PaymentOrder,
        material: Option<&AssignmentAdmissionMaterialV2>,
    ) -> StoreResult<Self> {
        let assignment = a.id();
        let prefix = kaspa_consensus_core::palw_state_v2::assignment_settlement_prefix_v2(assignment);
        let prefix = prefix.as_slice();
        let selected = || {
            aux.range((KERNEL_AUX_TABLE, prefix.to_vec())..)
                .take_while(move |((table, key), _)| *table == KERNEL_AUX_TABLE && key.starts_with(prefix))
        };
        let mut count = 0u64;
        // One unconsumed close at most. Expiry hashes the terms once.
        // Cancellation also checks the two bundle links, the signed ID
        // and the original bundle, before either directional walk can finish.
        use kaspa_consensus_core::palw_positive_court_v2::coordinator::assignment_body::{
            ASSIGNMENT_BUNDLE_BYTES_V2, ASSIGNMENT_TERMS_BYTES_V2,
        };
        let (close, mut charge) = match a.status {
            AssignmentStatusV2::Cancelled => (Some(a), 4 * ASSIGNMENT_TERMS_BYTES_V2 + ASSIGNMENT_BUNDLE_BYTES_V2),
            AssignmentStatusV2::ExpiredUnconsumed => (Some(a), ASSIGNMENT_TERMS_BYTES_V2),
            _ => (None, 0),
        };
        bound(charge, work)?;
        // A Case can have no payments. The selected Use and immutable
        // op9 fields must still be reopened before publishing history.
        let key = NativeRowKey::AssignmentUse(assignment).encode();
        let stored = aux.get(&(KERNEL_AUX_TABLE, key.clone()));
        let used = if let AssignmentStatusV2::Consumed { case, result } = a.status {
            let raw = stored.ok_or_else(|| corrupt("consumed Assignment lacks selected Use"))?;
            charge = bound(add(charge, raw.len() as u64)?, work)?;
            let NativeRowBody::AssignmentUse(u) = decode(&key, raw)? else { return Err(corrupt("Assignment Use kind")) };
            if u.assignment != assignment
                || u.case != case
                || u.result != result
                || u.binding.origin != u.origin
                || u.origin.accepted_daa >= a.bundle.terms.result_before_daa
                || !kaspa_consensus_core::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(a.origin, u.origin)
            {
                return Err(corrupt("Use differs from selected Assignment"));
            }
            // Charge before decoding. Missing originals fail the mandatory
            // bind check. Count both decoding and the byte comparison.
            for source in [
                NativeRowKey::Result(result),
                NativeRowKey::Case(case),
                NativeRowKey::Funding(case),
                NativeRowKey::AssignmentFunding(assignment),
            ] {
                if let Some(raw) = aux.get(&(KERNEL_AUX_TABLE, source.encode())) {
                    charge = bound(add(charge, mul(2, raw.len() as u64)?)?, work)?;
                }
            }
            charge = bound(add(charge, 2 * ASSIGNMENT_TERMS_BYTES_V2 + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)?, work)?;
            Some(u)
        } else {
            if stored.is_some() {
                return Err(corrupt("unused Assignment has a selected Use"));
            }
            None
        };
        let initial = Self {
            order,
            close,
            after_close: close.is_some() && matches!(order, PaymentOrder::Reopen),
            used,
            pending_bind: used.map(|_| a),
            work: charge,
            ..Self::default()
        };
        for (_, raw) in selected() {
            count = add(count, 1)?;
            // Decode once to index and once to compare. Never allocate by
            // head length, a peer's declared vector length or a sparse ordinal.
            charge = bound(add(charge, add(2, mul(2, raw.len() as u64)?)?)?, work)?;
        }
        if count == 0 {
            return Ok(initial);
        }
        let index = bound(mul(count, size_of::<Link<'_>>() as u64)?, heap)?;
        let comparisons = mul(count, u64::from(u64::BITS - count.leading_zeros()))?;
        charge = bound(add(charge, mul(2, comparisons)?)?, work)?;
        let mut lease = reserve_native_pending_requests_v1(index)
            .map_err(|e| capacity(&e.to_string()))?
            .ok_or_else(|| capacity("settlement index unavailable"))?;
        let n = usize::try_from(count).map_err(|_| capacity("settlement index address space"))?;
        let mut links = Vec::new();
        links.try_reserve_exact(n).map_err(|_| capacity("settlement index allocation"))?;
        if links.capacity() > n {
            return Err(capacity("settlement index exceeds reservation"));
        }
        lease.materialized_v1();
        let mut unused_refund: Option<AssignmentSettlementRow> = None;
        for ((_, key), raw) in selected() {
            let row = payment(key, raw)?;
            if let Some(m) = material {
                let mut left = work - charge;
                m.check_retained_join_debit_v2(aux, a, &row, heap - index, &mut left).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::WouldBlock {
                        capacity("retained personal debit relay budget")
                    } else {
                        corrupt("retained personal debit relay differs from the original Open")
                    }
                })?;
                charge = work - left;
            }
            if row.leg == Leg::Refund && !matches!(a.status, AssignmentStatusV2::Consumed { .. }) {
                // Both tranches must be on the same debit. The receipt
                // walk checks their consecutive ordinals and once IDs.
                if close.is_none()
                    || row.party != a.bundle.terms.payer
                    || row.recipient != a.bundle.terms.refund_payload
                    || unused_refund
                        .as_ref()
                        .is_some_and(|first| first.origin != row.origin || first.debit != row.debit || first.receipt != row.receipt)
                {
                    return Err(corrupt("unused refund differs from the original owner or debit"));
                }
                unused_refund = Some(row);
            }
            links.push(Link { at: position(row.origin), service: row.leg == Leg::ServiceFee, ordinal: row.ordinal, key, raw });
        }
        // Both readers must see the same predecessor across different
        // debits. Reverse only the traversal of whole payment groups.
        links.sort_unstable_by_key(|link| (link.at, link.ordinal));
        Ok(Self { links, work: charge, heap: index, _lease: Some(lease), unused_refund, ..initial })
    }

    // Cold reads walk backwards before exposing any forward callback.
    // Snapshot export already walks forwards. Within a debit the receipt
    // order is always ascending, including across ordinal 255 -> 256.
    pub(crate) fn check(&mut self, h: &AssignmentJournalHeaderV2, body: &[u8]) -> StoreResult<()> {
        let at = position(h.origin);
        let same = |a: &Link<'_>, b: &Link<'_>| a.at == b.at;
        let group = match self.order {
            PaymentOrder::Export => self.links[self.next..].chunk_by(same).next(),
            PaymentOrder::Reopen => self.links[..self.links.len() - self.next].chunk_by(same).next_back(),
        }
        .filter(|group| group[0].at == at)
        .ok_or_else(|| corrupt("settlement frame lacks its selected debit"))?;
        AssignmentControlBoundaryV2::check_retained_receipts_v2(
            h,
            body,
            self.used.as_ref(),
            group.iter().map(|link| payment(link.key, link.raw).ok()),
        )
        .map_err(|_| corrupt("settlement receipt order or Case differs from the selected debit"))?;
        self.next += group.len();
        Ok(())
    }

    pub(super) fn check_bind(
        &mut self,
        h: &AssignmentJournalHeaderV2,
        body: &[u8],
        read: impl FnMut(NativeRowKey) -> Option<NativeRowBody>,
    ) -> StoreResult<()> {
        let Some((a, u)) = self.pending_bind.zip(self.used.as_ref()) else {
            return Err(corrupt("unexpected or duplicate BindResult"));
        };
        if !AssignmentControlBoundaryV2::matches_retained_bind_v2(h, a, u, body, read) {
            return Err(corrupt("BindResult differs from the selected Use, Result or original funding"));
        }
        self.pending_bind = None;
        Ok(())
    }

    pub(super) fn retained_join(
        &mut self,
        header: &AssignmentJournalHeaderV2,
        body: &[u8],
        read: impl FnMut(NativeRowKey) -> Option<NativeRowBody>,
    ) -> StoreResult<u64> {
        let used = self.check_join()?.copied();
        self.joins.as_mut().ok_or_else(|| corrupt("Join lacks selected roster"))?.check(header, body, used.as_ref(), read)
    }

    pub(super) fn check_join(&self) -> StoreResult<Option<&AssignmentUseRow>> {
        if self.after_close {
            return Err(corrupt("Join after the selected cancellation or expiry"));
        }
        Ok(self.used.as_ref())
    }

    pub(crate) fn check_close(&mut self, frame: &AssignmentJournalFrameRow, body: &[u8]) -> StoreResult<()> {
        let a = self.close.ok_or_else(|| corrupt("unexpected or duplicate close"))?;
        use kaspa_consensus_core::palw_positive_assignment_funds_v2::{matches_retained_close_v2, unused_return_matches_v2};
        if !matches_retained_close_v2(&frame.header, a, body) {
            return Err(corrupt("close differs from the original assignment, policy or deadline"));
        }
        if self
            .unused_refund
            .as_ref()
            .is_some_and(|refund| !unused_return_matches_v2(a.status, a.bundle.terms.result_before_daa, frame, refund))
        {
            return Err(corrupt("unused refund lacks its original, earlier Cancel or Expire"));
        }
        self.close = None;
        self.after_close = !self.after_close;
        Ok(())
    }

    pub(crate) fn finish(self) -> StoreResult<()> {
        if self.close.is_some() {
            return Err(corrupt("selected Assignment lacks its close"));
        }
        if self.pending_bind.is_some() {
            return Err(corrupt("selected Use lacks its BindResult"));
        }
        if self.joins.as_ref().is_some_and(|j| j.remaining != 0) {
            return Err(corrupt("selected prover has no retained Join"));
        }
        self.finish_services()?;
        self.finish_debits()
    }

    pub(super) fn finish_debits(&self) -> StoreResult<()> {
        if self.next == self.links.len() { Ok(()) } else { Err(corrupt("unreferenced selected Assignment payment")) }
    }
}
