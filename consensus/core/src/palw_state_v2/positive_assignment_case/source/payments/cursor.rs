//! Reopen the actual Case C lock at its funding update. In forward and
//! reverse order alike the old Case and both bound relay pairs are visible.
//! A block boundary alone cannot recover this particular predecessor.
use super::*;
use crate::palw_positive_assignment_funds_v2::{
    case_cursor_value_v2, check_bound_initial_case_relay_v2, check_case_relay_continuation_account_v2, check_rotation_carriers_v2,
};
use crate::palw_state_v2::positive_assignment_funds::settlement::{case_progress, retained_reservation};

type Aux = BTreeMap<(u8, Vec<u8>), Vec<u8>>;

fn read(aux: &Aux, key: NativeRowKey) -> Result<Option<NativeRowBody>, PalwStateV2Error> {
    let k = (KERNEL_AUX_TABLE, key.encode());
    aux.get(&k).map(|bytes| NativeRowValue::decode(&k.1, bytes).map(|v| v.body).map_err(|_| mismatch())).transpose()
}

#[inline(never)]
pub(in crate::palw_state_v2::positive_assignment_case::source) fn bound(
    aux: &Aux,
    a: &AssignmentRow,
    case: &CaseRow,
    funds: &FundingRow,
    before: Option<&FundingRow>,
    refund_before: Option<u64>,
) -> Result<bool, PalwStateV2Error> {
    let funding = funds.current_outpoint.ok_or_else(mismatch)?;
    let purpose = RelayFundingPurposeV2::CaseC;
    let authorization = read(aux, NativeRowKey::FundingRelayAuthorization { funding, purpose })?;
    let custody = read(aux, NativeRowKey::FundingRelayCustody { funding, purpose })?;
    let (auth, c) = match (authorization, custody) {
        (None, None) => return Ok(false),
        (Some(NativeRowBody::FundingRelayAuthorization(auth)), Some(NativeRowBody::FundingRelayCustody(c))) => (auth, c),
        _ => return Err(mismatch()),
    };
    case_package(a, case, funds, before, refund_before, &auth, &c)
}

use crate::palw_positive_assignment_funds_v2::original_case_reservation_v2 as original_reservation;

impl crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2 {
    fn matches_case_reservation(self, a: &AssignmentRow, case: &CaseRow, funds: &FundingRow) -> bool {
        self.material == a.admission_material && original_reservation(a, case, funds)
    }

    /// R2 has no authority to shorten C's original refund window. Reopen
    /// the selected Case at registration, including the first funding coin.
    pub fn check_case_predecessor_v2(
        self,
        a: &AssignmentRow,
        case: &CaseRow,
        funds: &FundingRow,
        auth: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
    ) -> Result<(), PalwStateV2Error> {
        if !self.matches_case_reservation(a, case, funds)
            || !case_package(a, case, funds, None, Some(self.refund_before), auth, custody)?
        {
            return Err(mismatch());
        }
        Ok(())
    }
}

// Full has the selected pair already. Recompute the original reservation
// before trusting the rotation derived from it, even if both rows agree.
pub(in crate::palw_state_v2) fn full_package(
    a: &AssignmentRow,
    case: &CaseRow,
    funds: &FundingRow,
    refund_before: Option<u64>,
    auth: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    custody: &FundingRelayCustodyRowV2,
) -> Result<bool, PalwStateV2Error> {
    Ok(original_reservation(a, case, funds) && case_package(a, case, funds, None, refund_before, auth, custody)?)
}

fn case_package(
    a: &AssignmentRow,
    case: &CaseRow,
    funds: &FundingRow,
    before: Option<&FundingRow>,
    refund_before: Option<u64>,
    auth: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    c: &FundingRelayCustodyRowV2,
) -> Result<bool, PalwStateV2Error> {
    c.check_pair(auth).map_err(|_| mismatch())?;
    let Some(binding) = c.binding else { return Ok(false) };
    let t = &auth.terms;
    let contract = &a.bundle.terms;
    if a.status != (AssignmentStatusV2::Consumed { case: case.case, result: case.result })
        || case.case != funds.consent.case
        || Some(c.funding_outpoint) != funds.current_outpoint
        || c.purpose != RelayFundingPurposeV2::CaseC
        || t.assignment != a.id()
        || t.contract_network != contract.network
        || t.contract_ruleset != contract.ruleset
        || t.contract_anchor != contract.branch_anchor
        || t.payer_bond != contract.poster
        || t.payer != contract.payer
        || t.payer != funds.consent.payer
        || t.refund_payload != contract.refund_payload
        || t.refund_payload != funds.consent.refund_payload
        || auth.payer_key != funds.payer_key
        || t.expected_amount != case_cursor_value_v2(funds).map_err(|_| mismatch())?
        || binding.original_funding != funds.original_outpoint
        || binding.original_contract != funds.consent.id().0
        || binding.origin != funds.last_settlement.map_or(funds.funding_origin, |m| m.origin)
        || !retained_reservation(case.reservation, funds.last_settlement, c)
        || !prior_case_relay(auth.origin, binding.origin)
        || !crate::palw_positive_assignment_funds_v2::relay_covers_refund_v2(
            c.covered_until_daa(auth),
            auth.policy.rollback_margin_daa,
            a.source_consent.budget.retention_until,
            refund_before,
        )
    {
        return Err(mismatch());
    }
    if let Some(old) = before {
        // This is the new output at the payment CAS. Its own event has
        // not reached the selected Case head yet. Replay checks the old
        // head and charges the new payment against that prefix instead.
        check_case_relay_continuation_account_v2(t, a, old, auth.origin).map_err(|_| mismatch())?;
        return Ok(true);
    }
    selected_position(funds, case)?;
    unpaid_sources(funds, case)?;
    if funds.last_settlement.is_none() {
        check_bound_initial_case_relay_v2(auth, a, case.result, funds).map_err(|_| mismatch())?;
    } else {
        if t.expected_amount >= funds.initial_locked || !relay_origin_precedes_v2(funds.funding_origin, auth.origin) {
            return Err(mismatch());
        }
        check_rotation_carriers_v2(t, auth.origin).map_err(|_| mismatch())?;
    }
    Ok(true)
}

// The literal relay amount does not prove that only service fees have
// left C. Reopen the same live cursor for an R2 registration and Full
// as for an ordinary payment, including its position in the Case.
fn selected_position(before: &FundingRow, case: &CaseRow) -> Result<AcceptedOrigin, PalwStateV2Error> {
    let prior = crate::palw_positive_assignment_funds_v2::case_service_position_v2(before).map_err(|_| mismatch())?;
    if case.case != before.consent.case
        || case.liability != before.liability
        || (prior != case.last_event && !relay_origin_precedes_v2(prior, case.last_event))
    {
        return Err(mismatch());
    }
    Ok(prior)
}

// Preflight, native execution and replay must agree on which output
// the last accepted Case journal can actually spend.
pub(in crate::palw_state_v2::positive_assignment_case) fn check_head(
    before: &FundingRow,
    case: &CaseRow,
    head: &JournalHeadRow,
) -> Result<AcceptedOrigin, PalwStateV2Error> {
    if head.case != case.case || head.sequence == 0 || head.history.origin != case.last_event {
        return Err(mismatch());
    }
    selected_position(before, case)
}

// Both the ordinary payment and the dedicated Full interval must start
// from the last selected Case state. A prior debit cannot come from a
// later branch or from an event after the retained journal head.
#[inline(never)]
fn predecessor(
    aux: &Aux,
    before: &FundingRow,
    cut: AcceptedOrigin,
    verify: impl FnOnce(AssignmentId, &AssignmentRow, &CaseRow) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    let Some(NativeRowBody::Case(case)) = read(aux, NativeRowKey::Case(before.consent.case))? else { return Err(mismatch()) };
    let Some(NativeRowBody::Result(result)) = read(aux, NativeRowKey::Result(case.result))? else { return Err(mismatch()) };
    let id = AssignmentId(result.role_assignment.digest);
    let Some(NativeRowBody::Assignment(a)) = read(aux, NativeRowKey::Assignment(id))? else { return Err(mismatch()) };
    let Some(NativeRowBody::AssignmentUse(u)) = read(aux, NativeRowKey::AssignmentUse(id))? else { return Err(mismatch()) };
    let Some(NativeRowBody::JournalHead(head)) = read(aux, NativeRowKey::JournalHead(case.case))? else { return Err(mismatch()) };
    let prior = check_head(before, &case, &head)?;
    if before.current_outpoint.is_none()
        || a.status != (AssignmentStatusV2::Consumed { case: case.case, result: case.result })
        || result.role_assignment.origin != a.origin
        || (u.case, u.result, u.origin) != (case.case, case.result, before.funding_origin)
        || u.origin != result.origin
        || !relay_origin_precedes_v2(case.last_event, cut)
        || !relay_origin_precedes_v2(prior, cut)
    {
        return Err(mismatch());
    }
    verify(id, &a, &case)
}

// The terminal owner has already matched every marker, first receipt and
// refund against the reconstructed slot. Its separate close must follow the
// unmodified Case head. This function grants no authority to an r1 delta.
pub(in crate::palw_state_v2) fn full_predecessor(
    aux: &Aux,
    before: &FundingRow,
    assignment: AssignmentId,
    close: AcceptedOrigin,
) -> Result<(), PalwStateV2Error> {
    predecessor(aux, before, close, |id, _, case| {
        if id != assignment {
            return Err(mismatch());
        }
        // Only the live prefix owes the protected reserve. The terminal
        // payment itself may legitimately drain every remaining leg.
        unpaid_sources(before, case).map(|_| ())
    })
}

// Only the r1 source payment changes an installed C row. At this point
// the writer has updated the first receipts and bound the successor, but
// has not yet advanced the Case or its journal.
#[inline(never)]
pub(in crate::palw_state_v2) fn replay(aux: &Aux, key: &[u8], old: &[u8], new: Option<&[u8]>) -> Result<(), PalwStateV2Error> {
    let decode = |raw: &[u8]| match NativeRowValue::decode(key, raw).map_err(|_| mismatch())?.body {
        NativeRowBody::Funding(f) => Ok(f),
        _ => Err(mismatch()),
    };
    let before = decode(old)?;
    let after = decode(new.ok_or_else(mismatch)?)?;
    let event = after.last_settlement.ok_or_else(mismatch)?;
    if !case_progress(&before, &after)
        || before.fee.paid >= after.fee.paid
        || before.fee.burned != after.fee.burned
        || before.fee.refunded != after.fee.refunded
        || before.capital != after.capital
        || before.surplus != after.surplus
    {
        return Err(mismatch());
    }
    predecessor(aux, &before, event.origin, |_, a, case| {
        // The Case still reflects the prefix before this payment on
        // both attach and detach. Count all prior debits exactly once.
        unpaid_sources(&after, case)?;
        let had_relay = bound(aux, a, case, &before, None, None)?;
        // A cooperative contract cannot be upgraded by installing an R2
        // during replay. A required live R cannot vanish on this same CAS.
        if after.current_outpoint.is_some() && had_relay != bound(aux, a, case, &after, Some(&before), None)? {
            return Err(mismatch());
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::assignment::rows::AssignmentUseRow;

    fn put(aux: &mut Aux, body: NativeRowBody) {
        let key = (KERNEL_AUX_TABLE, body.key().encode());
        aux.insert(key, NativeRowValue::new(body).unwrap().encode().unwrap());
    }

    #[test]
    fn case_successor_reopens_the_original_reservation_even_when_the_balance_matches() {
        use crate::palw_positive_assignment_material_v2::{AssignmentRelayOpenV2, assigned_case_reservation_v2};
        let (_, _, mut case, mut f, _, _) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let (mut a, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture();
        a.status = AssignmentStatusV2::Consumed { case: case.case, result: case.result };
        let mut open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: a.bundle.terms.reserve_until_daa };
        case.reservation = assigned_case_reservation_v2(&a, f.funding_origin, &case, &f);
        assert!(open.matches_case_reservation(&a, &case, &f));
        // A later Case event can change without rewriting the initial pin.
        case.last_event.accepted_tx_ordinal ^= 1;
        assert!(open.matches_case_reservation(&a, &case, &f));
        let mut other = case;
        other.reservation.digest.0[0] ^= 1;
        assert!(!open.matches_case_reservation(&a, &other, &f));
        assert!(!original_reservation(&a, &other, &f));
        other = case;
        other.maturity_daa ^= 1;
        assert!(!open.matches_case_reservation(&a, &other, &f));
        f.original_outpoint.index ^= 1;
        assert!(!open.matches_case_reservation(&a, &case, &f));
        f.original_outpoint.index ^= 1;
        f.liability.digest.0[0] ^= 1;
        assert!(!open.matches_case_reservation(&a, &case, &f));
        f.liability.digest.0[0] ^= 1;
        open.material.digest.0[0] ^= 1;
        assert!(!open.matches_case_reservation(&a, &case, &f));
    }

    #[test]
    fn selected_case_rotation_and_full_reject_equal_value_capital_debits_and_late_cursors() {
        let (_, _, mut case, mut f, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let at = AcceptedOrigin {
            accepted_tx_ordinal: f.funding_origin.accepted_tx_ordinal + 1,
            event_ordinal: 0,
            carrier_transaction: NativeHash64([80; 64]),
            ..f.funding_origin
        };
        case.last_event = at;
        case.usage.fee = 2;
        f.last_settlement = Some(source_material(at).unwrap());
        f.current_outpoint = Some(NativeOutpoint { transaction: at.carrier_transaction, index: 1 });
        f.fee.paid = 2;
        f.fee.remaining -= 2;
        assert_eq!(selected_position(&f, &case).unwrap(), at);
        let mut changed = f.clone();
        changed.fee.paid -= 1;
        changed.fee.remaining += 1;
        changed.capital.remaining -= 1;
        changed.capital.paid += 1;
        assert_eq!(case_cursor_value_v2(&f).unwrap(), case_cursor_value_v2(&changed).unwrap());
        assert!(selected_position(&changed, &case).is_err());
        let mut changed = f.clone();
        changed.last_settlement.as_mut().unwrap().digest.0[0] ^= 1;
        assert!(selected_position(&changed, &case).is_err());
        case.last_event = f.funding_origin;
        assert!(selected_position(&f, &case).is_err());
    }

    #[test]
    fn case_payment_reopens_the_same_pre_event_head_on_attach_and_detach() {
        let (_, mut result, mut case, mut old, _, _) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let (mut a, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture();
        a.status = AssignmentStatusV2::Consumed { case: case.case, result: case.result };
        result.role_assignment = AcceptedMaterial { origin: a.origin, digest: a.id().0 };
        let used = AssignmentUseRow {
            assignment: a.id(),
            case: case.case,
            result: case.result,
            origin: result.origin,
            binding: AcceptedMaterial { origin: result.origin, digest: Digest([33; 64]) },
        };
        let origin = result.origin;
        let event = move |n: u8| {
            source_material(AcceptedOrigin {
                accepted_tx_ordinal: u32::from(n),
                event_ordinal: 0,
                carrier_transaction: NativeHash64([n; 64]),
                ..origin
            })
            .unwrap()
        };
        case.last_event = event(7).origin;
        case.usage.fee = 4;
        let head =
            JournalHeadRow { case: case.case, sequence: 7, previous: Digest([41; 64]), head: Digest([42; 64]), history: event(7) };
        old.last_settlement = None;
        let mut new = old.clone();
        new.fee.paid = 3;
        new.fee.remaining -= 3;
        new.last_settlement = Some(event(8));
        new.current_outpoint = Some(NativeOutpoint { transaction: event(8).origin.carrier_transaction, index: 1 });
        let key = NativeRowKey::Funding(case.case).encode();
        let encode = |row: &FundingRow| NativeRowValue::new(NativeRowBody::Funding(row.clone())).unwrap().encode().unwrap();
        let previous = encode(&old);
        let next = encode(&new);
        let check = |aux: &Aux, after: &[u8]| {
            crate::palw_state_v2::positive_assignment_funds::settlement::check_replay_tail(
                aux,
                KERNEL_AUX_TABLE,
                &key,
                Some(&previous),
                Some(after),
            )
        };
        let mut aux = Aux::new();
        put(&mut aux, NativeRowBody::Assignment(a));
        put(&mut aux, NativeRowBody::AssignmentUse(used));
        put(&mut aux, NativeRowBody::Case(case));
        put(&mut aux, NativeRowBody::JournalHead(head));
        put(&mut aux, NativeRowBody::Result(result));
        put(&mut aux, NativeRowBody::Funding(old));
        check(&aux, &next).unwrap();
        put(&mut aux, NativeRowBody::Funding(new.clone()));
        check(&aux, &next).unwrap();

        // A prior partial spend must be visible in the retained Case
        // journal even if the next carrier is later than both of them.
        let mut later = new.clone();
        later.fee.paid += 1;
        later.fee.remaining -= 1;
        later.last_settlement = Some(event(9));
        later.current_outpoint = Some(NativeOutpoint { transaction: event(9).origin.carrier_transaction, index: 1 });
        let again = |aux: &Aux, prior: &FundingRow| replay(aux, &key, &encode(prior), Some(&encode(&later)));
        assert!(again(&aux, &new).is_err());
        let save = aux.clone();
        put(&mut aux, NativeRowBody::Case(CaseRow { last_event: event(8).origin, ..case }));
        put(&mut aux, NativeRowBody::JournalHead(JournalHeadRow { sequence: 8, history: event(8), ..head }));
        again(&aux, &new).unwrap();
        let mut short = CaseRow { last_event: event(8).origin, ..case };
        let full = |aux: &Aux| full_predecessor(aux, &new, used.assignment, event(10).origin);
        short.usage.fee = new.fee.paid - 1;
        put(&mut aux, NativeRowBody::Case(short));
        assert!(full(&aux).is_err());
        short.usage.fee = new.fee.paid;
        put(&mut aux, NativeRowBody::Case(short));
        full(&aux).unwrap();
        assert!(again(&aux, &new).is_err());
        put(&mut aux, NativeRowBody::Funding(later.clone()));
        assert!(again(&aux, &new).is_err());
        put(&mut aux, NativeRowBody::Case(CaseRow { last_event: event(8).origin, ..case }));
        again(&aux, &new).unwrap();
        put(&mut aux, NativeRowBody::Funding(new.clone()));
        let mut displaced = new.clone();
        displaced.current_outpoint.as_mut().unwrap().transaction.0[0] ^= 1;
        assert!(again(&aux, &displaced).is_err());
        displaced = new.clone();
        displaced.last_settlement.as_mut().unwrap().digest.0[0] ^= 1;
        assert!(again(&aux, &displaced).is_err());
        aux = save;
        let mut wrong = new.clone();
        wrong.liability.digest.0[0] ^= 1;
        assert!(check(&aux, &encode(&wrong)).is_err());
        wrong = new;
        wrong.current_outpoint.as_mut().unwrap().index = 0;
        assert!(check(&aux, &encode(&wrong)).is_err());
        let mut changed = head;
        changed.history.origin.accepted_tx_ordinal += 1;
        put(&mut aux, NativeRowBody::JournalHead(changed));
        assert!(check(&aux, &next).is_err());
        put(&mut aux, NativeRowBody::JournalHead(head));
        aux.remove(&(KERNEL_AUX_TABLE, NativeRowKey::AssignmentUse(used.assignment).encode()));
        assert!(check(&aux, &next).is_err());
    }
}
