//! Reopen the actual Case C lock at its funding update. In forward and
//! reverse order alike the old Case and both bound relay pairs are visible.
//! A block boundary alone cannot recover this particular predecessor.
use super::*;
use crate::palw_positive_assignment_funds_v2::{
    case_cursor_value_v2, check_case_relay_continuation_account_v2, check_initial_case_relay_target_v2, check_rotation_carriers_v2,
};
use crate::palw_state_v2::positive_assignment_funds::settlement::retained_reservation;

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
    c.check_pair(&auth).map_err(|_| mismatch())?;
    let Some(binding) = c.binding else { return Ok(false) };
    let t = &auth.terms;
    let contract = &a.bundle.terms;
    if a.status != (AssignmentStatusV2::Consumed { case: case.case, result: case.result })
        || case.case != funds.consent.case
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
        || !retained_reservation(case.reservation, funds.last_settlement, &c)
        || !prior_case_relay(auth.origin, binding.origin)
    {
        return Err(mismatch());
    }
    if let Some(old) = before {
        check_case_relay_continuation_account_v2(t, a, old, auth.origin).map_err(|_| mismatch())?;
    } else if funds.last_settlement.is_none() {
        check_initial_case_relay_target_v2(
            t,
            &a.bundle,
            case.result,
            &funds.consent,
            funds.original_outpoint,
            funds.initial_locked,
            funds.funding_origin.accepted_daa,
        )
        .map_err(|_| mismatch())?;
    } else {
        if t.expected_amount >= funds.initial_locked || !relay_origin_precedes_v2(funds.funding_origin, auth.origin) {
            return Err(mismatch());
        }
        check_rotation_carriers_v2(t, auth.origin).map_err(|_| mismatch())?;
    }
    Ok(true)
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
    let Some(NativeRowBody::Case(case)) = read(aux, NativeRowKey::Case(before.consent.case))? else { return Err(mismatch()) };
    let Some(NativeRowBody::Result(result)) = read(aux, NativeRowKey::Result(case.result))? else { return Err(mismatch()) };
    let id = AssignmentId(result.role_assignment.digest);
    let Some(NativeRowBody::Assignment(a)) = read(aux, NativeRowKey::Assignment(id))? else { return Err(mismatch()) };
    let Some(NativeRowBody::AssignmentUse(u)) = read(aux, NativeRowKey::AssignmentUse(id))? else { return Err(mismatch()) };
    let Some(NativeRowBody::JournalHead(head)) = read(aux, NativeRowKey::JournalHead(case.case))? else { return Err(mismatch()) };
    let event = after.last_settlement.ok_or_else(mismatch)?;
    if a.status != (AssignmentStatusV2::Consumed { case: case.case, result: case.result })
        || result.role_assignment.origin != a.origin
        || (u.case, u.result, u.origin) != (case.case, case.result, before.funding_origin)
        || u.origin != result.origin
        || head.history.origin != case.last_event
        || !relay_origin_precedes_v2(case.last_event, event.origin)
        || event != source_material(event.origin)?
        || !relay_origin_precedes_v2(before.last_settlement.map_or(before.funding_origin, |m| m.origin), event.origin)
        || after.current_outpoint.is_some_and(|p| p.transaction != event.origin.carrier_transaction || p.index == 0)
        || before.fee.paid >= after.fee.paid
        || before.fee.burned != after.fee.burned
        || before.fee.refunded != after.fee.refunded
        || before.capital != after.capital
        || before.surplus != after.surplus
        || before.consent != after.consent
        || before.basis != after.basis
        || before.payer_signature != after.payer_signature
        || before.original_outpoint != after.original_outpoint
        || before.liability != after.liability
        || before.funding_origin != after.funding_origin
        || before.payer_key != after.payer_key
    {
        return Err(mismatch());
    }
    let had_relay = bound(aux, &a, &case, &before, None)?;
    // A cooperative contract cannot be upgraded by installing an R2
    // during replay. A required live R cannot vanish on this same CAS.
    if after.current_outpoint.is_some() && had_relay != bound(aux, &a, &case, &after, Some(&before))? {
        return Err(mismatch());
    }
    Ok(())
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
        let event = |n: u8| {
            source_material(AcceptedOrigin {
                accepted_tx_ordinal: u32::from(n),
                event_ordinal: 0,
                carrier_transaction: NativeHash64([n; 64]),
                ..result.origin
            })
            .unwrap()
        };
        case.last_event = event(7).origin;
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
