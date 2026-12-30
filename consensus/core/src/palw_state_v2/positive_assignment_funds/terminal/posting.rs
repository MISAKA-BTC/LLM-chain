//! Post a single original cursor from the frozen A/C/J inventory. Its
//! full-payment slot owns the lines and ordinals, so there is no extra
//! partial journal frame or second AssignmentSettlement row. Only the
//! literal marker, original C response and balance rows belong in aux.
use super::*;
use crate::{
    palw_positive_rows_v2::{PositiveRowErrorV2, restore::visit_assigned_sources_v2},
    palw_state_v2::positive_assignment_case::source::{payments, settle_first_response, source_material},
};
use misaka_palw_positive_contract::rows::ServiceReceiptRow;

fn mismatch() -> PalwStateV2Error {
    refused("full payment differs from the selected funding or first response")
}

pub(super) struct Changes {
    before: NativeRowBody,
    after: NativeRowBody,
    // Only unpaid Case responses, in literal payment order.
    responses: Vec<(ServiceReceiptRow, ServiceReceiptRow)>,
}

impl Account<'_> {
    // Frozen reconstructs the slot. Select its funding row from the retained
    // original contract, never from the purported paid balance or delta.
    pub(super) fn changes(&self, state: &PalwChainStateV2, slot: &batch::Full) -> Option<Changes> {
        self.project(state, slot, self.original(state)?)
    }

    pub(super) fn original(&self, state: &PalwChainStateV2) -> Option<NativeRowKey> {
        let rows = PositiveRowsV2::new(state);
        let id = self.assignment;
        let key = match self.purpose {
            Purpose::PosterA => {
                let NativeRowBody::Assignment(a) = rows.read(NativeRowKey::Assignment(id)).ok()??.body else { return None };
                if a.bundle.id() != self.contract {
                    return None;
                }
                NativeRowKey::AssignmentFunding(id)
            }
            Purpose::CaseC => {
                let NativeRowBody::AssignmentUse(u) = rows.read(NativeRowKey::AssignmentUse(id)).ok()??.body else { return None };
                let NativeRowBody::Case(c) = rows.read(NativeRowKey::Case(u.case)).ok()??.body else { return None };
                if c.reservation != self.reservation || c.result != u.result {
                    return None;
                }
                NativeRowKey::Funding(u.case)
            }
            Purpose::ProverJoin => {
                let key = NativeRowKey::FundingRelayAuthorization { funding: self.current, purpose: self.purpose };
                let NativeRowBody::FundingRelayAuthorization(auth) = rows.read(key).ok()??.body else { return None };
                NativeRowKey::AssignmentProverFunding { assignment: id, prover: auth.terms.payer_bond }
            }
        };
        Some(key)
    }

    fn project(&self, state: &PalwChainStateV2, slot: &batch::Full, key: NativeRowKey) -> Option<Changes> {
        let aux = &state.kernel_route_state_v1()?.aux;
        slot.check_unspent(aux)?;
        let body = PositiveRowsV2::new(state).read(key).ok()??.body;
        let (original, contract, reservation, liability, owner, refund) = match &body {
            NativeRowBody::AssignmentFunding(f) => {
                (f.original_outpoint, self.contract, f.reservation, f.liability, f.authorization.payer, f.authorization.refund_payload)
            }
            NativeRowBody::Funding(f) => {
                (f.original_outpoint, f.consent.id().0, self.reservation, f.liability, f.consent.payer, f.consent.refund_payload)
            }
            NativeRowBody::AssignmentProverFunding(f) => (
                f.original_outpoint,
                f.consent.id(),
                f.reservation,
                f.liability,
                f.consent.payer,
                Digest(kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes()),
            ),
            _ => return None,
        };
        if original != self.original
            || contract != self.contract
            || reservation != self.reservation
            || liability != self.liability
            || owner != self.owner
            || refund != self.refund
        {
            return None;
        }
        let before = body;
        let event = source_material(slot.origin).ok()?;
        let after = self.settled_body(before.clone(), event)?;
        if slot.assignment != self.assignment
            || slot.purpose != self.purpose
            || slot.input != self.current
            || slot.original != self.original
            || slot.before != self.legs
            || slot.after != self.final_legs()?
            || slot.contract != self.contract
            || slot.reservation != self.reservation
            || slot.liability != self.liability
            || slot.close != self.close
            || !precedes(self.close.origin, slot.origin)
            || slot.lines.is_empty()
            || before.key() != after.key()
        {
            return None;
        }
        if let NativeRowBody::AssignmentProverFunding(f) = &before {
            joined_account(aux, f)?;
        }
        let (provider, recipient) = fixed_provider(aux, self.assignment)?;
        if self.service.iter().any(|u| u.party != provider || u.recipient != recipient || u.account != original) {
            return None;
        }
        let responses = if self.purpose == Purpose::CaseC {
            let NativeRowBody::AssignmentUse(u) =
                PositiveRowsV2::new(state).read(NativeRowKey::AssignmentUse(self.assignment)).ok()??.body
            else {
                return None;
            };
            let mut unpaid = BTreeMap::new();
            visit_assigned_sources_v2(aux, &u, provider, |receipt, debit| {
                if debit.is_none()
                    && (unpaid.len() >= slot.lines.len() || unpaid.insert(receipt.response.digest.0, *receipt).is_some())
                {
                    return Err(PositiveRowErrorV2::InconsistentLinks);
                }
                Ok(())
            })
            .ok()?;
            responses(slot, unpaid, provider, recipient)?
        } else {
            Vec::new()
        };
        Some(Changes { before, after, responses })
    }
}

fn responses(
    slot: &batch::Full,
    mut unpaid: BTreeMap<[u8; 64], ServiceReceiptRow>,
    provider: PrincipalId,
    recipient: Digest,
) -> Option<Vec<(ServiceReceiptRow, ServiceReceiptRow)>> {
    let mut pairs = Vec::new();
    pairs.try_reserve_exact(unpaid.len()).ok()?;
    let event = source_material(slot.origin).ok()?;
    for line in &slot.lines {
        let Some(unit) = line.service else { continue };
        let original = unpaid.remove(&unit.id.0)?;
        if unit.id != original.response.digest
            || unit.purpose != prior::FIRST_RESPONSE
            || unit.account != slot.original
            || unit.party != provider
            || original.provider != provider
            || unit.recipient != recipient
            || unit.amount != line.amount
        {
            return None;
        }
        let paid = settle_first_response(original, slot.assignment, line.obligation, unit.proof, event).ok()?;
        pairs.push((original, paid));
    }
    unpaid.is_empty().then_some(pairs)
}

fn matches(state: &PalwChainStateV2, expected: &NativeRowBody) -> Option<()> {
    let actual = PositiveRowsV2::new(state).read(expected.key()).ok()??;
    (&actual.body == expected).then_some(())
}

impl Changes {
    pub(super) fn check_selected(&self, state: &PalwChainStateV2, account: &Account<'_>, slot: &batch::Full) -> Option<()> {
        // Reopen the original Assignment/Case/R on the paid prefix too. A
        // remaining balance row by itself is not the custody association.
        if account.original(state)? != self.after.key() {
            return None;
        }
        self.check_paid(state, slot)
    }

    fn check_paid(&self, state: &PalwChainStateV2, slot: &batch::Full) -> Option<()> {
        matches(state, &self.after)?;
        for (_, paid) in &self.responses {
            matches(state, &NativeRowBody::ServiceReceipt(*paid))?;
        }
        let aux = &state.kernel_route_state_v1()?.aux;
        if let NativeRowBody::Funding(before) = &self.before {
            payments::cursor::full_predecessor(aux, before, slot.assignment, slot.close.origin).ok()?;
        }
        for line in &slot.lines {
            batch::check_marker(aux, line, slot.input, Some(slot.origin))?;
        }
        Some(())
    }

    /// Locate the slot directly in the retained native block delta. Do
    /// not persist or accept an independent offset alongside the carrier.
    /// Other native operations may precede and follow this transaction.
    pub(super) fn locate(&self, slot: &batch::Full, delta: &PalwStateDeltaV2) -> Option<std::ops::Range<usize>> {
        let first = slot.lines.first()?.obligation.id_v1();
        let mut at = None;
        let keys: std::collections::BTreeSet<_> = slot.lines.iter().map(|line| line.obligation.id_v1()).collect();
        if keys.len() != slot.lines.len() {
            return None;
        }
        let mut found = 0usize;
        for (index, entry) in delta.entries.iter().enumerate() {
            if let PalwDeltaEntryV2::KernelRouteRow { table: PALW_SETTLEMENT_ONCE_TABLE_V1, key, .. } = entry {
                if keys.contains(key.as_slice()) {
                    found = found.checked_add(1)?;
                    if key.as_slice() == first.as_slice() {
                        at = Some(index);
                    }
                }
            }
        }
        if found != keys.len() {
            return None;
        }
        drop(keys);
        let start = at?;
        let end = start.checked_add(found)?.checked_add(self.responses.len())?.checked_add(1)?;
        let interval = record::interval(delta, slot.origin, start..end)?;
        self.check_entries(slot, interval)?;
        // Earlier partial spends may move this cursor. After the Full
        // neither its drained balance nor its paid C receipts may be
        // overwritten, even if a later write restores the expected bytes.
        // Borrow only keys from the already checked native interval.
        let paid: std::collections::BTreeSet<&[u8]> = interval
            .iter()
            .filter_map(|entry| match entry {
                PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, .. } => Some(key.as_slice()),
                _ => None,
            })
            .collect();
        // A Full C payment has its own slot. Even a temporary op12
        // tail for the same Case would give the debit two histories.
        let frozen = match &self.before {
            NativeRowBody::Funding(f) => {
                Some([NativeRowKey::Case(f.consent.case).encode(), NativeRowKey::JournalHead(f.consent.case).encode()])
            }
            _ => None,
        };
        if paid.len() != self.responses.len().checked_add(1)?
            || delta.entries.get(end..)?.iter().any(|entry| {
                matches!(entry, PalwDeltaEntryV2::KernelRouteRow {table: KERNEL_AUX_TABLE, key, ..}
                    if paid.contains(key.as_slice()) || frozen.as_ref().is_some_and(|keys| keys.contains(key)))
            })
        {
            return None;
        }
        Some(start..end)
    }

    /// Both attach and detach inspect the original forward interval.
    /// The full slot is separate from the finite ordinary journal.
    pub(super) fn check_entries(&self, slot: &batch::Full, entries: &[PalwDeltaEntryV2]) -> Option<()> {
        let mut entries = entries.iter();
        let mut pairs = self.responses.iter();
        let mut previous = None;
        let (mut paid, mut returned) = (0u64, 0u64);
        for line in &slot.lines {
            let once = entries.next()?;
            let marker = if let (Purpose::CaseC, Some(unit)) = (slot.purpose, line.service) {
                // The exact Full interval replaces the ordinary Case journal
                // tail. Its paid receipt pair must still satisfy the same
                // source-reader checks, including the original accepted duty.
                let (before, after, marker) =
                    payments::paid_pair(once, entries.next()?, slot.assignment, slot.input, source_material(slot.origin).ok()?)
                        .ok()?;
                if before.response != unit.proof
                    || before.response.digest != unit.id
                    || before.provider != unit.party
                    || unit.amount != marker.amount
                    || unit.account != slot.original
                    || unit.purpose != prior::FIRST_RESPONSE
                    || pairs.next()? != &(before, after)
                    || previous.is_some_and(|prev| !follows_service(prev, &unit))
                {
                    return None;
                }
                previous = line.service.as_ref();
                paid = paid.checked_add(marker.amount)?;
                marker
            } else {
                if slot.purpose == Purpose::CaseC {
                    if pairs.len() != 0 {
                        return None;
                    }
                    returned = returned.checked_add(line.amount)?;
                }
                let PalwDeltaEntryV2::KernelRouteRow { table: PALW_SETTLEMENT_ONCE_TABLE_V1, key, old: None, new: Some(bytes) } = once
                else {
                    return None;
                };
                let marker: PalwSettlementOnceRowV1 = borsh::from_slice(bytes).ok()?;
                marker.validate_v1(key).ok()?;
                marker
            };
            if marker != assignment_marker(line.obligation, slot.input, line.amount, slot.origin.accepted_daa) {
                return None;
            }
        }
        check_change(entries.next()?, &self.before, &self.after)?;
        if slot.purpose == Purpose::CaseC {
            let (NativeRowBody::Funding(old), NativeRowBody::Funding(new)) = (&self.before, &self.after) else { return None };
            // The UTXO coalesces the refund. Its once markers must still
            // return each original leg in order, including after partial
            // payments. Equal totals alone cannot identify those rights.
            let mut refunds = slot.lines.iter().skip(self.responses.len());
            for (index, (before, after)) in
                [(old.fee, new.fee), (old.capital, new.capital), (old.surplus, new.surplus)].into_iter().enumerate()
            {
                let amount = after.refunded.checked_sub(before.refunded)?;
                if amount == 0 {
                    continue;
                }
                let line = refunds.next()?;
                let expected = PalwSettlementObligationV1::assignment_return_v2(
                    slot.assignment,
                    old.original_outpoint,
                    u8::try_from(index + 1).ok()?,
                    old.consent.payer,
                    before.refunded,
                );
                if line.service.is_some() || line.amount != amount || line.obligation != expected {
                    return None;
                }
            }
            if refunds.next().is_some()
                || returned != slot.payment.returned
                || slot.payment.burned != 0
                || (returned > 0 && slot.payment.outputs.last() != Some(&(old.consent.refund_payload, returned)))
            {
                return None;
            }
            payments::check_full_balance(old, new, slot.input, source_material(slot.origin).ok()?, paid, returned).ok()?;
        }
        (entries.next().is_none() && pairs.next().is_none()).then_some(())
    }

    /// Called inside History's checkpoint, after the selected closure
    /// and each completed transaction have been independently replayed.
    pub(super) fn undo(
        &self,
        builder: &mut TransitionBuilder<'_>,
        slot: &batch::Full,
        forward: &[PalwDeltaEntryV2],
    ) -> Result<(), PalwStateV2Error> {
        self.check_entries(slot, forward).ok_or_else(mismatch)?;
        self.check_paid(&builder.state, slot).ok_or_else(mismatch)?;
        let start = builder.entries.len();
        builder.write_assignment_aux_v2(self.before.clone())?;
        let mut pairs = self.responses.iter().rev();
        for line in slot.lines.iter().rev() {
            if slot.purpose == Purpose::CaseC && line.service.is_some() {
                let (old, _) = pairs.next().ok_or_else(mismatch)?;
                builder.write_assignment_aux_v2(NativeRowBody::ServiceReceipt(*old))?;
            }
            builder.write_kernel_row_encoded_v1::<PalwSettlementOnceRowV1>(
                PALW_SETTLEMENT_ONCE_TABLE_V1,
                &line.obligation.id_v1(),
                None,
            )?;
        }
        let reverse = &builder.entries[start..];
        if reverse.len() != forward.len() || !reverse.iter().zip(forward.iter().rev()).all(|(a, b)| inverse(a, b)) {
            return Err(mismatch());
        }
        Ok(())
    }

    pub(super) fn write_posted(&self, builder: &mut TransitionBuilder<'_>, posted: &record::Posted) -> Result<(), PalwStateV2Error> {
        if builder.entries.len() != posted.interval.start {
            return Err(mismatch());
        }
        self.write_checked(builder, &posted.slot, |_, written| {
            posted.interval.start.checked_add(written.len()) == Some(posted.interval.end)
        })
    }

    #[cfg(test)]
    pub(super) fn write(&self, builder: &mut TransitionBuilder<'_>, slot: &batch::Full) -> Result<(), PalwStateV2Error> {
        self.write_checked(builder, slot, |_, _| true)
    }

    /// Rebuild the native rows in writer order, including index changes.
    /// On any discrepancy restore the entire existing builder checkpoint.
    pub(super) fn write_verified(
        &self,
        builder: &mut TransitionBuilder<'_>,
        slot: &batch::Full,
        forward: &[PalwDeltaEntryV2],
        verify: impl FnOnce(&PalwChainStateV2) -> bool,
    ) -> Result<(), PalwStateV2Error> {
        self.check_entries(slot, forward).ok_or_else(mismatch)?;
        self.write_checked(builder, slot, |state, written| written == forward && verify(state))
    }

    fn write_checked(
        &self,
        builder: &mut TransitionBuilder<'_>,
        slot: &batch::Full,
        verify: impl FnOnce(&PalwChainStateV2, &[PalwDeltaEntryV2]) -> bool,
    ) -> Result<(), PalwStateV2Error> {
        matches(&builder.state, &self.before).ok_or_else(mismatch)?;
        let checkpoint = builder.try_checkpoint()?;
        let first = builder.entries.len();
        let result = (|| {
            let mut pairs = self.responses.iter();
            for line in &slot.lines {
                builder.write_assignment_once_v2(line.obligation, slot.input, line.amount, slot.origin.accepted_daa)?;
                if slot.purpose == Purpose::CaseC && line.service.is_some() {
                    let (old, new) = pairs.next().ok_or_else(mismatch)?;
                    matches(&builder.state, &NativeRowBody::ServiceReceipt(*old)).ok_or_else(mismatch)?;
                    builder.write_assignment_aux_v2(NativeRowBody::ServiceReceipt(*new))?;
                }
            }
            builder.write_assignment_aux_v2(self.after.clone())?;
            self.check_entries(slot, &builder.entries[first..]).ok_or_else(mismatch)?;
            self.check_paid(&builder.state, slot).ok_or_else(mismatch)?;
            verify(&builder.state, &builder.entries[first..]).then_some(()).ok_or_else(mismatch)
        })();
        if result.is_err() {
            builder.restore(checkpoint);
        }
        result
    }
}

fn check_change(entry: &PalwDeltaEntryV2, before: &NativeRowBody, after: &NativeRowBody) -> Option<()> {
    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(old), new: Some(new) } = entry else { return None };
    (NativeRowValue::decode(key, old).ok()?.body == *before && NativeRowValue::decode(key, new).ok()?.body == *after).then_some(())
}

fn inverse(rev: &PalwDeltaEntryV2, original: &PalwDeltaEntryV2) -> bool {
    use PalwDeltaEntryV2::KernelRouteRow as Row;
    matches!((rev,original),(Row{table,key,old,new},Row{table:t,key:k,old:from,new:to})
        if (table,key,old,new)==(t,k,to,from))
}

#[cfg(test)]
pub(super) mod tests;
