//! Forward and reverse replay both see the original Assignment and the
//! installed continuation at the AssignmentFunding compare-and-swap.
use super::*;
use crate::palw_positive_assignment_funds_v2::{
    assignment_relay_rotation_reservation_v2, check_assignment_relay_continuation_account_v2, r1_service_reserve_v2,
    relay_origin_precedes_v2, relay_registered_before_funding_v2,
};
use misaka_palw_positive_contract::assignment::{
    funding_relay::RelayFundingPurposeV2::PosterA,
    funding_relay_rows::{FundingRelayBindingV2, FundingRelayCustodyRowV2},
    rows::AssignmentRow,
};

fn covers_poster_reserve(a: &AssignmentRow, until: u64, margin: u64) -> bool {
    until.checked_sub(margin).is_some_and(|end| end >= a.bundle.terms.reserve_until_daa)
}

impl crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2 {
    // Only the pending R2 insertion and its undo expose this exact cursor.
    // A competing registration may legitimately outlive that cursor at a tip.
    // The original Open reader still checks the full refund deadline.
    #[inline(never)]
    pub(crate) fn check_replayed_predecessor_v2(
        aux: &Aux,
        next: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_assignment_funds_v2::check_case_relay_continuation_account_v2;
        use crate::palw_state_v2::positive_assignment_case::source::payments::cursor::full_package;
        use misaka_palw_positive_contract::assignment::{
            funding_relay::{RelayFundingPurposeV2::CaseC, RelayTargetV2},
            rows::AssignmentStatusV2,
        };
        let terms = &next.terms;
        let RelayTargetV2::Continuation { predecessor: funding, .. } = terms.target else { return Err(mismatch()) };
        let id = terms.assignment;
        let Some(NativeRowBody::Assignment(a)) = get(aux, NativeRowKey::Assignment(id))? else { return Err(mismatch()) };
        let purpose = terms.funding_purpose;
        let margin = next.policy.rollback_margin_daa;
        match purpose {
            PosterA => {
                let Some(NativeRowBody::AssignmentFunding(f)) = get(aux, NativeRowKey::AssignmentFunding(id))? else {
                    return Err(mismatch());
                };
                check_assignment_relay_continuation_account_v2(terms, &a, &f, next.origin).map_err(|_| mismatch())?;
                if next.payer_key != f.payer_key
                    || !covers_poster_reserve(&a, terms.custody_until_daa, margin)
                    || !bound(aux, &a, &f, None)?
                {
                    return Err(mismatch());
                }
            }
            CaseC => {
                let AssignmentStatusV2::Consumed { case, .. } = a.status else { return Err(mismatch()) };
                let Some(NativeRowBody::Funding(f)) = get(aux, NativeRowKey::Funding(case))? else { return Err(mismatch()) };
                check_case_relay_continuation_account_v2(terms, &a, &f, next.origin).map_err(|_| mismatch())?;
                let Some(NativeRowBody::Case(c)) = get(aux, NativeRowKey::Case(case))? else { return Err(mismatch()) };
                let Some(NativeRowBody::FundingRelayAuthorization(old)) =
                    get(aux, NativeRowKey::FundingRelayAuthorization { funding, purpose })?
                else {
                    return Err(mismatch());
                };
                let Some(NativeRowBody::FundingRelayCustody(hold)) = get(aux, NativeRowKey::FundingRelayCustody { funding, purpose })?
                else {
                    return Err(mismatch());
                };
                if next.payer_key != f.payer_key || !full_package(&a, &c, &f, None, &old, &hold)? {
                    return Err(mismatch());
                }
            }
            _ => return Err(mismatch()),
        }
        Ok(())
    }

    /// Use the settlement owner's full bound package checks at R2 as well.
    /// The new registration cannot repair a detached or expired A reservation.
    pub fn check_poster_predecessor_v2(
        self,
        a: &AssignmentRow,
        f: &AssignmentFundingRow,
        next: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
        next_margin: u64,
        auth: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
    ) -> Result<(), PalwStateV2Error> {
        if self.material != a.admission_material
            || !covers_poster_reserve(a, next.custody_until_daa, next_margin)
            || !poster_package(a, f, None, auth, custody)?
        {
            return Err(mismatch());
        }
        Ok(())
    }
}

fn expect_binding(
    a: &AssignmentRow,
    f: &AssignmentFundingRow,
    after: &AssignmentFundingRow,
    package: &FundingRelayCustodyRowV2,
) -> Result<(), PalwStateV2Error> {
    let at = after.last_settlement.ok_or_else(mismatch)?.origin;
    let previous = f.last_settlement.map_or(f.funding_origin, |e| e.origin);
    if f.current_outpoint.is_none()
        || !r1_service_reserve_v2(f, after.fee.paid, after.earned_service_due)
        || Some(package.funding_outpoint) != after.current_outpoint
        || package.purpose != PosterA
        || !relay_origin_precedes_v2(previous, package.material.origin)
        || !relay_registered_before_funding_v2(package.material.origin, at)
        || package.binding
            != Some(FundingRelayBindingV2 {
                origin: at,
                predecessor: f.current_outpoint,
                original_funding: f.original_outpoint,
                original_contract: a.bundle.id(),
                reservation: assignment_relay_rotation_reservation_v2(at, a.reservation, package.reservation),
            })
    {
        return Err(mismatch());
    }
    Ok(())
}

// Only the pending-to-bound field can change. Signature bytes, material,
// retention and reservation must survive a detach exactly as registered.
pub(super) fn transition(
    entry: &PalwDeltaEntryV2,
    a: &AssignmentRow,
    before: &AssignmentFundingRow,
    after: &AssignmentFundingRow,
) -> Result<(), PalwStateV2Error> {
    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(old), new: Some(new) } = entry else {
        return Err(mismatch());
    };
    let NativeRowBody::FundingRelayCustody(mut prior) = native(key, old)? else { return Err(mismatch()) };
    let NativeRowBody::FundingRelayCustody(next) = native(key, new)? else { return Err(mismatch()) };
    if prior.binding.is_some() {
        return Err(mismatch());
    }
    expect_binding(a, before, after, &next)?;
    prior.binding = next.binding;
    if prior != next {
        return Err(mismatch());
    }
    Ok(())
}

type Aux = BTreeMap<(u8, Vec<u8>), Vec<u8>>;

fn get(aux: &Aux, k: NativeRowKey) -> Result<Option<NativeRowBody>, PalwStateV2Error> {
    let key = (KERNEL_AUX_TABLE, k.encode());
    aux.get(&key).map(|bytes| native(&key.1, bytes)).transpose()
}

#[inline(never)]
fn bound(
    aux: &Aux,
    a: &AssignmentRow,
    f: &AssignmentFundingRow,
    prior: Option<&AssignmentFundingRow>,
) -> Result<bool, PalwStateV2Error> {
    let Some(funding) = f.current_outpoint else { return Err(mismatch()) };
    let purpose = PosterA;
    let pair = (
        get(aux, NativeRowKey::FundingRelayCustody { funding, purpose })?,
        get(aux, NativeRowKey::FundingRelayAuthorization { funding, purpose })?,
    );
    let (custody, auth) = match pair {
        (None, None) => return Ok(false),
        (Some(NativeRowBody::FundingRelayCustody(c)), Some(NativeRowBody::FundingRelayAuthorization(r))) => (c, r),
        _ => return Err(mismatch()),
    };
    poster_package(a, f, prior, &auth, &custody)
}

// Preview and forward or reverse replay must apply identical rules to
// the same bound cursor. Callers keep their own missing-row semantics.
pub(in crate::palw_state_v2) fn poster_package(
    a: &AssignmentRow,
    f: &AssignmentFundingRow,
    prior: Option<&AssignmentFundingRow>,
    auth: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    custody: &FundingRelayCustodyRowV2,
) -> Result<bool, PalwStateV2Error> {
    custody.check_pair(auth).map_err(|_| mismatch())?;
    let Some(binding) = custody.binding else { return Ok(false) };
    if f.reservation != a.reservation
        || f.current_outpoint != Some(custody.funding_outpoint)
        || custody.purpose != PosterA
        || !retained_reservation(a.reservation, f.last_settlement, custody)
        || auth.terms.assignment != a.id()
        || auth.terms.expected_amount != f.remaining().map_err(|_| mismatch())?
        || auth.payer_key != f.payer_key
        || binding.origin != f.last_settlement.map_or(f.funding_origin, |m| m.origin)
        || binding.original_funding != f.original_outpoint
        || binding.original_contract != a.bundle.id()
        || !relay_registered_before_funding_v2(auth.origin, binding.origin)
        || !covers_poster_reserve(a, custody.covered_until_daa(auth), auth.policy.rollback_margin_daa)
    {
        return Err(mismatch());
    }
    if f.last_settlement.is_none() {
        crate::palw_positive_assignment_funds_v2::check_initial_assignment_relay_target_v2(
            &auth.terms,
            &a.bundle,
            f.original_outpoint,
            f.initial_locked,
            f.funding_origin.accepted_daa,
        )
        .map_err(|_| mismatch())?;
    } else if prior.is_none() {
        // The old cursor can itself be a continuation. Its registration
        // and spend are distinct from the original funding transaction.
        let signed = &a.bundle.terms;
        let terms = &auth.terms;
        if terms.contract_network != signed.network
            || terms.contract_ruleset != signed.ruleset
            || terms.contract_anchor != signed.branch_anchor
            || terms.payer_bond != signed.poster
            || terms.payer != signed.payer
            || terms.refund_payload != signed.refund_payload
            || terms.expected_amount >= f.initial_locked
            || !relay_origin_precedes_v2(f.funding_origin, auth.origin)
        {
            return Err(mismatch());
        }
        crate::palw_positive_assignment_funds_v2::check_rotation_carriers_v2(terms, auth.origin).map_err(|_| mismatch())?;
    }
    if let Some(before) = prior {
        check_assignment_relay_continuation_account_v2(&auth.terms, a, before, auth.origin).map_err(|_| mismatch())?;
        expect_binding(a, before, f, custody)?;
    }
    Ok(true)
}

// The debit changes A before the Assignment, frame and head. On detach
// those three writes have already been undone at the same funding CAS.
// A restored balance therefore needs the very same selected original,
// including the end of the journal that preceded this payment.
#[inline(never)]
pub(super) fn previous_cursor(
    aux: &Aux,
    a: &AssignmentRow,
    before: &AssignmentFundingRow,
    after: &AssignmentFundingRow,
) -> Result<(), PalwStateV2Error> {
    use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2 as Status;
    let id = a.id();
    let Some(NativeRowBody::AssignmentJournalHead(head)) = get(aux, NativeRowKey::AssignmentJournalHead(id))? else {
        return Err(mismatch());
    };
    let ordinal = head.next_ordinal.checked_sub(1).ok_or_else(mismatch)?;
    let Some(NativeRowBody::AssignmentJournalFrame(frame)) =
        get(aux, NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal })?
    else {
        return Err(mismatch());
    };
    let next = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: head.next_ordinal };
    let event = after.last_settlement.ok_or_else(mismatch)?;
    if before.assignment != id
        || before.original_outpoint != after.original_outpoint
        || a.origin != before.funding_origin
        || a.reservation != before.reservation
        || a.liability != before.liability
        || a.bundle.funding != before.authorization
        || head.origin != a.last_event
        || head.origin != frame.header.origin
        || head.last_frame != frame.header.id()
        || head.retention_until_daa < a.bundle.terms.reserve_until_daa
        || event.origin.accepted_daa >= head.retention_until_daa
        || !relay_origin_precedes_v2(head.origin, event.origin)
        || aux.contains_key(&(KERNEL_AUX_TABLE, next.encode()))
    {
        return Err(mismatch());
    }
    let settlement = frame.header.kind == AssignmentJournalEventKindV2::Settlement;
    if !settlement || before.last_settlement != Some(frame.payload) {
        if before.last_settlement.is_some_and(|last| !relay_origin_precedes_v2(last.origin, head.origin)) {
            return Err(mismatch());
        }
        if settlement {
            // A may follow a J payment, but only the actual bound
            // personal successor can explain an intervening debit.
            super::personal::at_frame(aux, id, frame.payload)?;
        }
    }
    match (a.status, get(aux, NativeRowKey::AssignmentUse(id))?) {
        (Status::Consumed { case, result }, Some(NativeRowBody::AssignmentUse(u)))
            if (case, result) == (u.case, u.result)
                && (if frame.header.kind == AssignmentJournalEventKindV2::BindResult {
                    u.origin == head.origin && u.binding.digest == head.last_frame
                } else {
                    relay_origin_precedes_v2(u.origin, head.origin)
                }) =>
        {
            Ok(())
        }
        (status @ (Status::Cancelled | Status::ExpiredUnconsumed), None)
            if crate::palw_positive_assignment_funds_v2::unused_close_status_v2(
                frame.header.kind,
                frame.header.origin.accepted_daa,
                a.bundle.terms.result_before_daa,
            ) == Some(status) =>
        {
            Ok(())
        }
        (Status::Open, None)
            if !matches!(
                frame.header.kind,
                AssignmentJournalEventKindV2::BindResult | AssignmentJournalEventKindV2::Cancel | AssignmentJournalEventKindV2::Expire
            ) =>
        {
            Ok(())
        }
        _ => Err(mismatch()),
    }
}

#[inline(never)]
pub(super) fn replay(aux: &Aux, id: AssignmentId, key: &[u8], old: &[u8], new: Option<&[u8]>) -> Result<(), PalwStateV2Error> {
    let NativeRowBody::AssignmentFunding(before) = native(key, old)? else { return Err(mismatch()) };
    let NativeRowBody::AssignmentFunding(after) = native(key, new.ok_or_else(mismatch)?)? else { return Err(mismatch()) };
    let Some(NativeRowBody::Assignment(a)) = get(aux, NativeRowKey::Assignment(id))? else { return Err(mismatch()) };
    previous_cursor(aux, &a, &before, &after)?;
    // Pre-relay A has no binding to reopen at this CAS.
    if !r1_service_reserve_v2(&before, after.fee.paid, after.earned_service_due) {
        return Err(mismatch());
    }
    if after.current_outpoint.is_some() {
        check_worker_reserves(a.status, &before, &after)?;
    }
    let original_bound = bound(aux, &a, &before, None)?;
    // Pre-relay A remains pre-relay. A live R cannot silently disappear
    // at a partial payment, nor can pending custody authorize a successor.
    if after.current_outpoint.is_some() && original_bound != bound(aux, &a, &after, Some(&before))? {
        return Err(mismatch());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
    use misaka_palw_positive_contract::{identity::SIGNATURE_BYTES, rows::NativeHash64};

    fn encoded(body: NativeRowBody) -> Vec<u8> {
        NativeRowValue::new(body).unwrap().encode().unwrap()
    }

    #[test]
    fn retained_cursor_reopens_the_original_or_rotated_reservation_for_its_own_purpose() {
        use crate::palw_positive_assignment_funds_v2::case_relay_rotation_reservation_v2;
        use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::CaseC;
        let (a, f, tx, _) = journal_fixture();
        let initial = a.reservation;
        let pending = AcceptedMaterial { digest: Digest([4; 64]), ..initial };
        let mut custody = FundingRelayCustodyRowV2 {
            funding_outpoint: f.original_outpoint,
            purpose: PosterA,
            terms: Digest([88; 64]),
            relay_signature: [5; SIGNATURE_BYTES],
            material: pending,
            reservation: pending,
            retention_until_daa: 520,
            binding: None,
        };
        assert!(!retained_reservation(initial, None, &custody));
        custody.binding = Some(FundingRelayBindingV2 {
            origin: initial.origin,
            original_funding: f.original_outpoint,
            predecessor: None,
            original_contract: a.bundle.id(),
            reservation: initial,
        });
        assert!(retained_reservation(initial, None, &custody));
        custody.binding.as_mut().unwrap().reservation = pending;
        assert!(!retained_reservation(initial, None, &custody));

        let at = AcceptedOrigin {
            accepting_block: NativeHash64([8; 64]),
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            accepted_blue_score: 20,
            accepted_daa: 20,
            ..initial.origin
        };
        let last = AcceptedMaterial { origin: at, digest: Digest([5; 64]) };
        custody.funding_outpoint = NativeOutpoint { transaction: at.carrier_transaction, index: 1 };
        let binding = custody.binding.as_mut().unwrap();
        binding.origin = at;
        binding.predecessor = Some(f.original_outpoint);
        binding.reservation = assignment_relay_rotation_reservation_v2(at, initial, pending);
        assert!(retained_reservation(initial, Some(last), &custody));
        assert!(!retained_reservation(initial, None, &custody));
        assert!(!retained_reservation(pending, Some(last), &custody));
        custody.purpose = misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::ProverJoin;
        let personal = AcceptedMaterial { digest: Digest([72; 64]), ..initial };
        assert!(!retained_reservation(personal, Some(last), &custody));
        custody.binding.as_mut().unwrap().reservation = assignment_relay_rotation_reservation_v2(at, personal, pending);
        assert!(retained_reservation(personal, Some(last), &custody));
        assert!(!retained_reservation(initial, Some(last), &custody));
        custody.binding.as_mut().unwrap().reservation = assignment_relay_rotation_reservation_v2(at, initial, pending);
        custody.purpose = CaseC;
        assert!(!retained_reservation(initial, Some(last), &custody));
        custody.binding.as_mut().unwrap().reservation = case_relay_rotation_reservation_v2(at, initial, pending);
        assert!(retained_reservation(initial, Some(last), &custody));
        let mut detached = last;
        detached.origin.accepting_block.0[0] ^= 1;
        assert!(!retained_reservation(initial, Some(detached), &custody));
        custody.reservation.digest.0[0] ^= 1;
        assert!(!retained_reservation(initial, Some(last), &custody));
    }

    #[test]
    fn poster_rotation_changes_only_the_binding_at_the_previous_coin() {
        let (a, f, tx, _) = journal_fixture();
        let mut after = f.clone();
        let at = AcceptedOrigin {
            accepting_block: NativeHash64([8; 64]),
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            accepted_blue_score: 20,
            accepted_daa: 20,
            ..f.funding_origin
        };
        let registration = AcceptedOrigin {
            accepting_block: NativeHash64([7; 64]),
            carrier_transaction: NativeHash64([9; 64]),
            accepted_blue_score: 15,
            accepted_daa: 15,
            ..f.funding_origin
        };
        let point = NativeOutpoint { transaction: at.carrier_transaction, index: 1 };
        after.current_outpoint = Some(point);
        after.last_settlement = Some(AcceptedMaterial { origin: at, digest: Digest([5; 64]) });
        after.fee.remaining -= 5;
        after.fee.paid += 5;
        after.earned_service_due = 0;
        let material = AcceptedMaterial { origin: registration, digest: Digest([4; 64]) };
        let old = FundingRelayCustodyRowV2 {
            funding_outpoint: point,
            purpose: PosterA,
            terms: Digest([88; 64]),
            relay_signature: [5; SIGNATURE_BYTES],
            material,
            reservation: material,
            retention_until_daa: 520,
            binding: None,
        };
        let mut bound = old.clone();
        bound.binding = Some(FundingRelayBindingV2 {
            origin: at,
            predecessor: f.current_outpoint,
            original_funding: f.original_outpoint,
            original_contract: a.bundle.id(),
            reservation: assignment_relay_rotation_reservation_v2(at, a.reservation, old.reservation),
        });
        let apply = |prior: &FundingRelayCustodyRowV2, next: &FundingRelayCustodyRowV2| {
            let entry = PalwDeltaEntryV2::KernelRouteRow {
                table: KERNEL_AUX_TABLE,
                key: NativeRowKey::FundingRelayCustody { funding: point, purpose: PosterA }.encode(),
                old: Some(encoded(NativeRowBody::FundingRelayCustody(prior.clone()))),
                new: Some(encoded(NativeRowBody::FundingRelayCustody(next.clone()))),
            };
            transition(&entry, &a, &f, &after)
        };
        apply(&old, &bound).unwrap();
        let mut stale = after.clone();
        stale.earned_service_due = 1;
        stale.validate_shape().unwrap();
        assert!(expect_binding(&a, &f, &stale, &bound).is_err());
        assert!(apply(&bound, &bound).is_err());
        let mut changed = bound.clone();
        changed.relay_signature[0] ^= 1;
        assert!(apply(&old, &changed).is_err());
        let mut changed = bound.clone();
        changed.binding.as_mut().unwrap().predecessor.as_mut().unwrap().index += 1;
        assert!(apply(&old, &changed).is_err());
        let mut changed = bound.clone();
        changed.binding.as_mut().unwrap().reservation.digest.0[0] ^= 1;
        assert!(apply(&old, &changed).is_err());
        let mut stale = f.clone();
        stale.last_settlement = Some(material);
        assert!(expect_binding(&a, &stale, &after, &bound).is_err());
    }
}
