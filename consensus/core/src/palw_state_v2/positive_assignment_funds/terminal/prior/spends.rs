//! Shared physical controls for poster and joined-prover partial payments.
//! A Case source payment belongs to its separate Case journal.
use super::*;
use misaka_palw_positive_contract::assignment::{
    funding_relay_rows::{FundingRelayAuthorizationRowV2, FundingRelayCustodyRowV2},
    journal::{ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, AssignmentJournalRecordViewV2},
};

pub(in super::super) struct Spends<'a> {
    pub(in super::super) prefix: &'a PalwChainStateV2,
    pub(in super::super) controls: &'a [NativeCommittedAssignmentRecordV2],
    pub(in super::super) max_payload: u64,
    pub(in super::super) remaining: usize,
}

pub(super) struct Event<'a> {
    pub prior: PositiveRowsV2<'a>,
    pub post: PositiveRowsV2<'a>,
    pub a: PositiveAssignmentRowsV2,
    pub carrier: &'a NativeAcceptedCaseCarriageV2,
    pub payload: AcceptedMaterial,
}

impl<'a> Spends<'a> {
    // Every selected Settlement must have an actual debit, including if
    // the supplied account and journal could otherwise both omit it.
    #[inline(never)]
    pub(super) fn reopen(&mut self, group: &[AssignmentSettlementRow]) -> Option<Event<'a>> {
        let first = group.first()?;
        let at = first.origin;
        let assignment = first.assignment;
        let i = self.controls.partition_point(|c| precedes(c.carriage().origin(), at));
        let record = self.controls.get(i)?;
        let ordinal = u64::try_from(i).ok()?.checked_add(1)?;
        let key = NativeRowKey::AssignmentJournalFrame { assignment, ordinal };
        let NativeRowBody::AssignmentJournalFrame(frame) = PositiveRowsV2::new(self.prefix).read(key).ok()??.body else { return None };
        let limit = self.max_payload.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)?;
        let data = AssignmentJournalRecordViewV2::decode(record.raw(), limit).ok()?;
        if frame.header.kind != AssignmentJournalEventKindV2::Settlement || frame.header.origin != at || data.frame() != frame {
            return None;
        }
        let (boundary, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(&data, self.max_payload).ok()?;
        let carrier = record.carriage();
        let before = carrier.prefix_state().ok()?;
        if carrier.origin() != at
            || boundary.selected_parent.0 != carrier.selected_parent().as_bytes()
            || carrier.selected_parent() != before.last_point()?.block
            || boundary.pre_event_root.0 != before.state_root().as_bytes()
            || carrier.transaction().subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || carrier.transaction().payload.strip_prefix(&[1, 0, 176])? != body
        {
            return None;
        }
        boundary.check_populated_data(carrier.transaction(), carrier.entries(), carrier.fee()).ok()?;
        let prior = PositiveRowsV2::new(before);
        let a = prior.assignment(assignment).ok()?;
        let expected = frame.append_to(Some(&a.journal), a.journal.retention_until_daa).ok()?;
        // The first subsequent Assignment control still owns the post-spend
        // cursor. A further payment may replace it before closure.
        let after = match self.controls.get(i.checked_add(1)?) {
            Some(next) => next.carriage().prefix_state().ok()?,
            None => self.prefix,
        };
        let post = PositiveRowsV2::new(after);
        let mut advanced = a.assignment.clone();
        if advanced.last_event != a.journal.origin || !precedes(advanced.last_event, at) {
            return None;
        }
        advanced.last_event = at;
        if post.read(NativeRowKey::Assignment(assignment)).ok()??.body != NativeRowBody::Assignment(advanced)
            || post.read(NativeRowKey::AssignmentJournalHead(assignment)).ok()??.body != NativeRowBody::AssignmentJournalHead(expected)
            || post.read(key).ok()??.body != NativeRowBody::AssignmentJournalFrame(frame)
            || prior.read(key).ok()?.is_some()
        {
            return None;
        }
        let before_aux = &before.kernel_route_state_v1()?.aux;
        let after_aux = &after.kernel_route_state_v1()?.aux;
        let selected = &self.prefix.kernel_route_state_v1()?.aux;
        for row in group {
            let key = NativeRowKey::AssignmentSettlement { assignment, leg: row.leg, party: row.party, ordinal: row.ordinal };
            let once = (PALW_SETTLEMENT_ONCE_TABLE_V1, row.once.digest.0.to_vec());
            if row.assignment != assignment
                || row.funding != first.funding
                || row.origin != at
                || row.debit != first.debit
                || prior.read(key).ok()?.is_some()
                || post.read(key).ok()??.body != NativeRowBody::AssignmentSettlement(*row)
                || before_aux.contains_key(&once)
            {
                return None;
            }
            retained(after_aux, selected, once)?;
        }
        self.remaining = self.remaining.checked_sub(1)?;
        Some(Event { prior, post, a, carrier, payload: frame.payload })
    }
}

pub(super) fn relay(
    rows: &PositiveRowsV2<'_>,
    funding: NativeOutpoint,
    purpose: Purpose,
) -> Option<(FundingRelayAuthorizationRowV2, FundingRelayCustodyRowV2)> {
    let NativeRowBody::FundingRelayAuthorization(r) =
        rows.read(NativeRowKey::FundingRelayAuthorization { funding, purpose }).ok()??.body
    else {
        return None;
    };
    let NativeRowBody::FundingRelayCustody(c) = rows.read(NativeRowKey::FundingRelayCustody { funding, purpose }).ok()??.body else {
        return None;
    };
    Some((r, c))
}
