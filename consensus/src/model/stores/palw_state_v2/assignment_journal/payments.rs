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

type Position = (u64, u32, u32);
fn position(at: AcceptedOrigin) -> Position {
    (at.accepted_blue_score, at.accepted_tx_ordinal, at.event_ordinal)
}

struct Link<'a> {
    at: Position,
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

#[derive(Clone, Copy)]
pub(crate) enum PaymentOrder {
    Export,
    Reopen,
}

#[derive(Default)]
pub(crate) struct Payments<'a> {
    links: Vec<Link<'a>>,
    used: Option<AssignmentUseRow>,
    close: Option<&'a AssignmentRow>,
    // One decision per unused return, independent of journal walk direction.
    unused_refund: Option<AssignmentSettlementRow>,
    next: usize,
    pub(crate) work: u64,
    pub(crate) heap: u64,
    _lease: Option<NativeDemandLeaseV1>,
}

impl<'a> Payments<'a> {
    pub(crate) fn open(
        aux: &'a PositiveAuxRowsV2,
        a: &'a AssignmentRow,
        heap: u64,
        work: u64,
        order: PaymentOrder,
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
        for (_, raw) in selected() {
            count = add(count, 1)?;
            // Decode once to index and once to compare. Never allocate by
            // head length, a peer's declared vector length or a sparse ordinal.
            charge = bound(add(charge, add(2, mul(2, raw.len() as u64)?)?)?, work)?;
        }
        if count == 0 {
            return Ok(Self { close, work: charge, ..Self::default() });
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
            links.push(Link { at: position(row.origin), ordinal: row.ordinal, key, raw });
        }
        match order {
            PaymentOrder::Export => links.sort_unstable_by_key(|link| (link.at, link.ordinal)),
            PaymentOrder::Reopen => links.sort_unstable_by_key(|link| (std::cmp::Reverse(link.at), link.ordinal)),
        }
        let used = if let AssignmentStatusV2::Consumed { case, result } = a.status {
            let key = NativeRowKey::AssignmentUse(assignment).encode();
            let raw = aux.get(&(KERNEL_AUX_TABLE, key.clone())).ok_or_else(|| corrupt("settlement lacks selected Use"))?;
            charge = bound(add(charge, raw.len() as u64)?, work)?;
            let NativeRowBody::AssignmentUse(u) = decode(&key, raw)? else { return Err(corrupt("settlement Use kind")) };
            if u.assignment != assignment || u.case != case || u.result != result {
                return Err(corrupt("settlement Use differs from selected Assignment"));
            }
            Some(u)
        } else {
            None
        };
        Ok(Self { links, used, close, unused_refund, next: 0, work: charge, heap: index, _lease: Some(lease) })
    }

    // Cold reads walk backwards before exposing any forward callback.
    // Snapshot export already walks forwards. Within a debit the receipt
    // order is always ascending, including across ordinal 255 -> 256.
    pub(crate) fn check(&mut self, h: &AssignmentJournalHeaderV2, body: &[u8]) -> StoreResult<()> {
        let at = position(h.origin);
        let pending = &self.links[self.next..];
        let group = &pending[..pending.iter().take_while(|link| link.at == at).count()];
        if group.is_empty() {
            return Err(corrupt("settlement frame lacks its selected debit"));
        }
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
        Ok(())
    }

    pub(crate) fn finish(self) -> StoreResult<()> {
        if self.close.is_some() {
            return Err(corrupt("selected Assignment lacks its close"));
        }
        if self.next == self.links.len() { Ok(()) } else { Err(corrupt("unreferenced selected Assignment payment")) }
    }
}
