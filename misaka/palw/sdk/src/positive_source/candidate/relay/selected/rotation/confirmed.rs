//! A selected child commits the block that spent C. A later source
//! response may advance the Case head in that block, but another C
//! debit requires a separate intervening registration.
use super::*;

// At this checkpoint another event can follow the payment only in
// this same accepting block. Blue score or DAA alone is not an edge.
fn includes_payment(paid: AcceptedOrigin, head: AcceptedOrigin) -> bool {
    paid == head
        || (paid.accepting_block == head.accepting_block
            && paid.accepted_daa == head.accepted_daa
            && paid.accepted_blue_score == head.accepted_blue_score
            && (paid.accepted_tx_ordinal, paid.event_ordinal) < (head.accepted_tx_ordinal, head.event_ordinal))
}

#[inline(never)]
fn committed(
    after: &PalwStateCarriageVerifiedV1,
    input: &CaseRelayInputsV2,
    room: &mut Room,
    schedule: &AssignmentWorkScheduleV2,
    open: AssignmentRelayOpenV2,
    expected: &FundingRow,
) -> io::Result<Box<Pair>> {
    let id = input.case.case;
    let funding = expected.current_outpoint.ok_or_else(held)?;
    let at = expected.last_settlement.ok_or_else(held)?.origin;
    if Hash64::from_bytes(at.accepting_block.0) != after.parent || at.accepted_daa != after.parent_daa {
        return Err(held());
    }
    let mut read = |k| committed_body(&after.state, room, schedule, k);
    let NativeRowBody::AssignmentUse(used) = read(NativeRowKey::AssignmentUse(input.assignment.id()))? else {
        return Err(held());
    };
    let NativeRowBody::Funding(f) = read(NativeRowKey::Funding(id))? else { return Err(held()) };
    let NativeRowBody::Case(case) = read(NativeRowKey::Case(id))? else { return Err(held()) };
    let NativeRowBody::JournalHead(head) = read(NativeRowKey::JournalHead(id))? else { return Err(held()) };
    if &f != expected
        || used.case != id
        || used.origin != f.funding_origin
        || used.result != case.result
        || case.result != input.case.result
        || case.service != input.case.service
        || case.reservation != input.case.reservation
        || head.sequence == 0
        || head.history.origin != case.last_event
        || !includes_payment(at, case.last_event)
    {
        return Err(held());
    }
    let purpose = RelayFundingPurposeV2::CaseC;
    let NativeRowBody::FundingRelayAuthorization(auth) = read(NativeRowKey::FundingRelayAuthorization { funding, purpose })? else {
        return Err(held());
    };
    let NativeRowBody::FundingRelayCustody(custody) = read(NativeRowKey::FundingRelayCustody { funding, purpose })? else {
        return Err(held());
    };
    // This is the consensus check for an already bound cursor. It
    // recomputes its original reserve, remaining fee floor, liability
    // and position relative to the Case head, without signing anything.
    open.check_case_predecessor_v2(&input.assignment, &case, &f, &auth, &custody).map_err(|_| held())?;
    Ok(Box::new((auth, custody)))
}

impl Trace {
    pub(in super::super) fn last(
        &self,
        after: &PalwStateCarriageVerifiedV1,
        input: &CaseRelayInputsV2,
        room: &mut Room,
        schedule: &AssignmentWorkScheduleV2,
    ) -> io::Result<()> {
        let pair = committed(after, input, room, schedule, self.open, &input.funding)?;
        if pair.0 != input.bound.0 || pair.1 != input.bound.1 {
            return Err(held());
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(in super::super) fn intermediate(
        &mut self,
        after: &PalwStateCarriageVerifiedV1,
        input: &CaseRelayInputsV2,
        room: &mut Room,
        schedule: &AssignmentWorkScheduleV2,
        paid: AcceptedOrigin,
        tx: &Transaction,
        payees: usize,
    ) -> io::Result<()> {
        let output = tx.outputs.get(payees).ok_or_else(held)?;
        let point = point(tx, u32::try_from(payees).map_err(|_| capacity())?);
        let mut expected = Box::new(input.funding.clone());
        expected.current_outpoint = Some(point);
        expected.last_settlement = Some(AcceptedMaterial { origin: paid, digest: Digest(paid.carrier_transaction.0) });
        expected.fee = prior_fee(expected.fee, expected.initial_locked, output.value)?;
        let pair = committed(after, input, room, schedule, self.open, &expected)?;
        let pending = self.pending.as_mut().ok_or_else(held)?;
        let binding = pair.1.binding.ok_or_else(held)?;
        if pending.0 != pair.0
            || binding.origin != paid
            || binding.predecessor.map(native_assignment_outpoint_v2) != Some(tx.inputs.first().ok_or_else(held)?.previous_outpoint)
        {
            return Err(held());
        }
        // Keep the exact binding as an additional constraint on the
        // next spend's prefix, not as a replacement for its signatures.
        installed(&mut pending.1, &pair.1)
    }
}

#[test]
fn immediate_case_head_can_advance_but_not_to_another_accepting_block() {
    let paid = AcceptedOrigin {
        accepting_block: NativeHash64([14; 64]),
        carrier_block: NativeHash64([12; 64]),
        carrier_transaction: NativeHash64([9; 64]),
        accepted_tx_ordinal: 5,
        event_ordinal: 0,
        accepted_daa: 16,
        accepted_blue_score: 18,
    };
    let later = AcceptedOrigin { accepted_tx_ordinal: 6, carrier_transaction: NativeHash64([10; 64]), ..paid };
    assert!(includes_payment(paid, paid));
    assert!(includes_payment(paid, later));
    assert!(!includes_payment(later, paid));
    assert!(!includes_payment(paid, AcceptedOrigin { accepted_tx_ordinal: 5, ..later }));
    assert!(!includes_payment(paid, AcceptedOrigin { accepting_block: NativeHash64([17; 64]), ..later }));
    assert!(!includes_payment(paid, AcceptedOrigin { accepted_daa: 17, ..later }));
}
