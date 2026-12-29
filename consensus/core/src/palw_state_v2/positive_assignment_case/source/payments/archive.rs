//! Connect the original Case debit interval to the actual Full carrier. A
//! total, or the final set of paid receipt keys, does not establish order.
use super::*;
use crate::palw_native_settlement_v1::conditional;
use crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2;
use crate::palw_state_v2::positive_assignment_funds::{
    fixed_provider,
    settlement::archive::{interval, output},
};
use crate::tx::{Transaction, UtxoEntry};

// The established r1 op12 encodes its receipt vector last. Compare to
// the original wire by fixed fields and individual fixed-size receipts;
// no allocation or admission decision based on an untrusted wire count.
pub(super) fn ordered(
    tx: &Transaction,
    entries: &[PalwDeltaEntryV2],
    assignment: AssignmentId,
    case: CaseId,
    recipient: Digest,
) -> Result<(usize, u64), PalwStateV2Error> {
    let funding_index = entries
        .iter()
        .position(|entry| {
            let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, .. } = entry else { return false };
            matches!(key_kind(key), Ok(NativeRowKey::Funding(_)))
        })
        .ok_or_else(mismatch)?;
    let count = u32::try_from(funding_index / 2).map_err(|_| mismatch())?;
    let header = (2u16, 1u16, 12u8, assignment, Some(case), count);
    let size = borsh::object_length(&header).map_err(|_| mismatch())?;
    let (prefix, mut remaining) = tx.payload.get(3..).and_then(|bytes| bytes.split_at_checked(size)).ok_or_else(mismatch)?;
    if count == 0 || !canonical_equal(&header, prefix) {
        return Err(mismatch());
    }
    let mut paid = 0u64;
    for (index, pair_entries) in entries[..funding_index].chunks_exact(2).enumerate() {
        let (r, _) = pair(&pair_entries[1], receipt)?;
        let bytes = borsh::object_length(&r.response).map_err(|_| mismatch())?;
        let (next, tail) = remaining.split_at_checked(bytes).ok_or_else(mismatch)?;
        if !canonical_equal(&r.response, next) {
            return Err(mismatch());
        }
        remaining = tail;
        let PalwDeltaEntryV2::KernelRouteRow { table: PALW_SETTLEMENT_ONCE_TABLE_V1, new: Some(raw), .. } = &pair_entries[0] else {
            return Err(mismatch());
        };
        let marker: PalwSettlementOnceRowV1 = borsh::from_slice(raw).map_err(|_| mismatch())?;
        output(tx, index, recipient, marker.amount)?;
        paid = paid.checked_add(marker.amount).ok_or_else(mismatch)?;
    }
    if !remaining.is_empty() {
        return Err(mismatch());
    }
    Ok((funding_index / 2, paid))
}

impl AssignmentCaseBoundaryV2 {
    /// The native archive has already resolved parent, origin and actual
    /// populated inputs. Replay of original service prices remains mandatory.
    pub fn check_archived_case_debit_v2(
        &self,
        (prefix, selected): (&PalwChainStateV2, &PalwChainStateV2),
        delta: &PalwStateDeltaV2,
        record: CaseJournalRecordView<'_>,
        tx: &Transaction,
        populated: &[UtxoEntry],
    ) -> Result<(), PalwStateV2Error> {
        self.check_populated_data(tx, populated, self.fee).map_err(|_| mismatch())?;
        let header = record.header();
        if header.origin != self.origin
            || header.case != self.case
            || header.sequence <= 1
            || header.kind != misaka_palw_positive_contract::journal::CaseJournalEventKind::NativeTransaction
            || !assigned_case_native_carrier_matches_v2(tx, record)
        {
            return Err(mismatch());
        }
        let entries = interval((prefix, selected), delta, self.origin, self.before_delta_end, NativeRowKey::JournalHead(self.case))?;
        let NativeRowBody::Result(result) = required(prefix, NativeRowKey::Result(header.result))? else { return Err(mismatch()) };
        let assignment = AssignmentId(result.role_assignment.digest);
        let (provider, recipient) =
            fixed_provider(&prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux, assignment).ok_or_else(mismatch)?;
        let m = check_group(entries, assignment, provider)?;
        if m.head.head != record.head()
            || m.head.history != record.history()
            || m.head.sequence != header.sequence
            || m.head.previous != header.previous
            || m.case.result != header.result
            || m.case.coverage.scope != header.scope
        {
            return Err(mismatch());
        }
        let (count, paid) = ordered(tx, entries, assignment, self.case, recipient)?;
        let NativeRowBody::Funding(f) = required(prefix, NativeRowKey::Funding(self.case))? else { return Err(mismatch()) };
        let locked = crate::palw_positive_assignment_funds_v2::case_cursor_value_v2(&f).map_err(|_| mismatch())?;
        if f.current_outpoint != Some(m.debit)
            || !conditional::locked_input(tx, populated, native_assignment_outpoint_v2(m.debit), locked, &f.consent.refund_payload.0)
        {
            return Err(mismatch());
        }
        let remainder = conditional::remaining(locked, paid, 0, 0).ok_or_else(mismatch)?;
        if remainder != 0 {
            output(tx, count, f.consent.refund_payload, remainder)?;
        }
        let first_change = count.checked_add(usize::from(remainder != 0)).ok_or_else(mismatch)?;
        if conditional::external_fee(tx, populated.iter().skip(1).map(|e| e.amount), first_change) != Some(self.fee) {
            return Err(mismatch());
        }
        Ok(())
    }
}
