//! Reopen the poster's partial spends before deducting paid services or
//! returning the remainder. The original Case or unused-close owner still
//! establishes the worker outcome and actual Finish, Cancel or Expire.
use super::*;
use crate::palw_positive_assignment_funds_v2::{FailedPosterReturnV2, assignment_tx_precedes_v2, check_predecessor_package_v2};
use misaka_palw_positive_contract::{assignment::rows::AssignmentSettlementLegV2 as Leg, identity::CaseId};

// At most two fixed services and either the worker payment or the two
// worker/surplus return tranches. Keep no unbounded receipt list.
#[derive(Default)]
pub(super) struct Paid {
    rows: [Option<AssignmentSettlementRow>; 4],
}

impl Paid {
    pub(super) fn add(&mut self, row: AssignmentSettlementRow) -> Option<()> {
        if row.funding != AssignmentSettlementFundingV2::Poster || matches!(row.leg, Leg::Burn | Leg::CapitalReturn) {
            return None;
        }
        *self.rows.iter_mut().find(|slot| slot.is_none())? = Some(row);
        Some(())
    }

    fn visit(mut self, mut visit: impl FnMut(&[AssignmentSettlementRow]) -> Option<()>) -> Option<()> {
        self.rows.sort_unstable_by_key(|slot| {
            slot.map(|s| {
                let at = s.origin;
                (at.accepted_blue_score, at.accepted_tx_ordinal, at.event_ordinal, s.ordinal)
            })
        });
        let mut rows = self.rows.into_iter().flatten().peekable();
        while let Some(first) = rows.next() {
            if rows.peek().is_some_and(|r| r.origin == first.origin) {
                let second = rows.next()?;
                if first.leg != second.leg || rows.peek().is_some_and(|r| r.origin == first.origin) {
                    return None;
                }
                visit(&[first, second])?;
            } else {
                visit(&[first])?;
            }
        }
        Some(())
    }

    pub(super) fn check(
        self,
        rooted: &PositiveAssignmentRowsV2,
        account: &Account<'_>,
        spends: &mut Spends<'_>,
        aux: &Aux,
    ) -> Option<()> {
        let f = &rooted.funding;
        let mut cursor = Cursor::initial(f);
        let mut active = None;
        self.visit(|group| {
            let event = spends.reopen(group)?;
            if let Some(close) = spends.unused_close.as_ref() {
                if group.first()?.leg == Leg::Refund
                    && (event.a.assignment.status != rooted.assignment.status
                        || event.a.use_row.is_some()
                        || event.a.journal.next_ordinal <= close.header.ordinal
                        || event
                            .prior
                            .read(NativeRowKey::AssignmentJournalFrame { assignment: f.assignment, ordinal: close.header.ordinal })
                            .ok()??
                            .body
                            != NativeRowBody::AssignmentJournalFrame(*close))
                {
                    return None;
                }
            }
            let before = &event.carrier.prefix_state().ok()?.kernel_route_state_v1()?.aux;
            spends::retained_rotation(active, before, event.after_aux, aux, cursor.current, Purpose::PosterA)?;
            let old = &event.a.funding;
            cursor.matches(old, f)?;
            let NativeRowBody::AssignmentFunding(after) = event.post.read(NativeRowKey::AssignmentFunding(f.assignment)).ok()??.body
            else {
                return None;
            };
            after.validate_shape().ok()?;
            let at = event.payload.origin;
            if old.earned_service_due != unpaid_fixed(account, at, old.fee.paid)?
                || after.earned_service_due != unpaid_fixed(account, at, after.fee.paid)?
            {
                return None;
            }
            let carrier = event.carrier;
            check_debit(
                old,
                &after,
                event.payload,
                group,
                aux,
                event.a.use_row.map(|u| u.case),
                carrier.transaction(),
                carrier.entries(),
                carrier.fee(),
            )?;
            cursor.advance(&event, &after)?;
            active = Some(event.after_aux);
            Some(())
        })?;
        cursor.matches(f, f)?;
        if let Some(bound) = active {
            spends::retained_pair(bound, aux, cursor.current, Purpose::PosterA, true)?;
        }
        Some(())
    }
}

struct Cursor {
    current: NativeOutpoint,
    last: Option<AcceptedMaterial>,
    legs: [BalanceLeg; 4],
}

impl Cursor {
    fn initial(f: &AssignmentFundingRow) -> Self {
        Self {
            current: f.original_outpoint,
            last: None,
            legs: [f.worker, f.fee, f.capital, f.surplus].map(|l| BalanceLeg {
                initial: l.initial,
                remaining: l.initial,
                paid: 0,
                refunded: 0,
                burned: 0,
            }),
        }
    }

    fn matches(&self, row: &AssignmentFundingRow, original: &AssignmentFundingRow) -> Option<()> {
        row.validate_shape().ok()?;
        (crate::palw_state_v2::positive_assignment::inventory::same_poster_source_v2(original, row)
            && row.current_outpoint == Some(self.current)
            && row.last_settlement == self.last
            && self.legs == [row.worker, row.fee, row.capital, row.surplus]
            && row.worker_reserve == row.worker.remaining
            && row.liability_floor == row.capital.initial
            && row.capital.remaining == row.capital.initial)
            .then_some(())
    }

    fn advance(&mut self, event: &spends::Event<'_>, after: &AssignmentFundingRow) -> Option<()> {
        let old = &event.a.funding;
        let a = &event.a.assignment;
        let next = after.current_outpoint?;
        let purpose = Purpose::PosterA;
        let (previous, hold) = spends::relay(&event.prior, self.current, purpose)?;
        let (pending, mut pending_custody) = spends::relay(&event.prior, next, purpose)?;
        let (auth, bound) = spends::relay(&event.post, next, purpose)?;
        if !settlement::poster_package(a, old, None, &previous, &hold).ok()?
            || pending != auth
            || pending_custody.binding.is_some()
            || !settlement::poster_package(a, after, Some(old), &auth, &bound).ok()?
        {
            return None;
        }
        check_predecessor_package_v2(
            &auth.terms,
            &previous,
            &hold,
            &old.payer_key,
            self.last.map_or(old.funding_origin, |s| s.origin),
            old.remaining().ok()?,
        )
        .ok()?;
        pending_custody.binding = bound.binding;
        if pending_custody != bound {
            return None;
        }
        self.current = next;
        self.last = Some(event.payload);
        self.legs = [after.worker, after.fee, after.capital, after.surplus];
        Some(())
    }
}

#[allow(clippy::too_many_arguments)]
fn check_debit(
    old: &AssignmentFundingRow,
    after: &AssignmentFundingRow,
    event: AcceptedMaterial,
    group: &[AssignmentSettlementRow],
    aux: &Aux,
    case: Option<CaseId>,
    tx: &Transaction,
    entries: &[UtxoEntry],
    fee: u64,
) -> Option<()> {
    let first = group.first()?;
    let debit = old.current_outpoint?;
    let created = old.last_settlement.map_or(old.funding_origin, |s| s.origin);
    let owner = &old.authorization.refund_payload.0;
    if group.len() > 2
        || !assignment_tx_precedes_v2(created, event.origin)
        || !tx.id_is_current()
        || tx.id().as_bytes() != event.origin.carrier_transaction.0
        || after.last_settlement != Some(event)
        || !conditional::locked_input(tx, entries, native_assignment_outpoint_v2(debit), created, old.remaining().ok()?, owner)
    {
        return None;
    }
    let mut paid = settlement::Paid::default();
    let mut spend = conditional::Spend::new(tx);
    let mut refunds = FailedPosterReturnV2::default();
    let mut returned = 0u64;
    for row in group {
        if row.debit != debit
            || row.leg != first.leg
            || row.assignment != old.assignment
            || row.funding != AssignmentSettlementFundingV2::Poster
            || row.origin != event.origin
            || !precedes(row.receipt.origin, row.origin)
        {
            return None;
        }
        let key = row.once.digest.0;
        let marker = checked_assignment_marker(
            &key,
            aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, key.to_vec()))?,
            debit,
            event.origin.accepted_daa,
        )?;
        if marker.amount != row.amount || row.once.origin != event.origin {
            return None;
        }
        paid.record(old, *row, marker).ok()?;
        match row.leg {
            Leg::ServiceFee | Leg::WorkerPayment => {
                spend.pay(&row.recipient.0, row.amount).ok()?;
            }
            Leg::Refund => {
                refunds.observe(old, row).ok()?;
                returned = returned.checked_add(row.amount)?;
            }
            _ => return None,
        }
    }
    if first.leg == Leg::Refund {
        refunds.complete(after).ok()??;
    } else if first.leg == Leg::ServiceFee && spend.paid() > old.earned_service_due {
        return None;
    }
    settlement::receipts::ordered(
        tx.payload.strip_prefix(&[1, 0, 176])?,
        old.assignment,
        case,
        group.iter().map(|row| Ok((row.leg, row.receipt))),
    )
    .ok()?;
    let tail = spend.finish(entries.iter().map(|e| e.amount), owner, returned, 0).ok()?;
    if tail.gross_fee != fee
        || tail.continued != after.remaining().ok()?
        || after.current_outpoint != Some(NativeOutpoint { transaction: event.origin.carrier_transaction, index: tail.continuation? })
        || after.worker_reserve != after.worker.remaining
        || after.liability_floor != old.liability_floor
    {
        return None;
    }
    paid.reconcile(old, after).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::{
        identity::PUBKEY_BYTES,
        rows::{AcceptedOrigin, NativeHash64},
    };

    fn at(f: &AssignmentFundingRow, tx: &Transaction) -> AcceptedMaterial {
        AcceptedMaterial {
            origin: AcceptedOrigin {
                carrier_transaction: NativeHash64(tx.id().as_bytes()),
                accepted_tx_ordinal: f.funding_origin.accepted_tx_ordinal + 2,
                ..f.funding_origin
            },
            digest: Digest([23; 64]),
        }
    }

    fn payment(
        aux: &mut Aux,
        f: &AssignmentFundingRow,
        event: AcceptedMaterial,
        due: &AssignmentAuthorizedDueV2,
        ordinal: u64,
    ) -> AssignmentSettlementRow {
        let debit = f.current_outpoint.unwrap();
        let marker = assignment_marker(due.obligation(f).unwrap(), debit, due.amount, event.origin.accepted_daa);
        let key = marker.obligation.id_v1();
        aux.insert((PALW_SETTLEMENT_ONCE_TABLE_V1, key.to_vec()), borsh::to_vec(&marker).unwrap());
        AssignmentSettlementRow {
            assignment: f.assignment,
            funding: AssignmentSettlementFundingV2::Poster,
            leg: due.kind,
            party: due.party,
            ordinal,
            debit,
            recipient: due.recipient,
            amount: due.amount,
            receipt: due.receipt,
            once: AcceptedMaterial { origin: event.origin, digest: Digest(key) },
            origin: event.origin,
        }
    }

    #[test]
    fn poster_debit_requires_the_ordered_service_receipt_and_the_actual_continuation() {
        let (f, tx, entries, auth) = fixture(&[17; PUBKEY_BYTES]);
        let event = at(&f, &tx);
        let mut aux = Aux::new();
        let row = payment(&mut aux, &f, event, &auth.dues[0], 255);
        let mut after = f.clone();
        after.current_outpoint = Some(NativeOutpoint { transaction: event.origin.carrier_transaction, index: 1 });
        after.last_settlement = Some(event);
        after.fee.paid = 5;
        after.fee.remaining -= 5;
        after.earned_service_due = 0;
        let check = |r, new: &AssignmentFundingRow, fee| check_debit(&f, new, event, &[r], &aux, None, &tx, &entries, fee);
        check(row, &after, 10).unwrap();
        let mut unpaid = after.clone();
        unpaid.earned_service_due = 1;
        unpaid.validate_shape().unwrap();
        assert!(check(row, &unpaid, 10).is_none());
        assert!(check(row, &after, 9).is_none());
        assert!(check(AssignmentSettlementRow { recipient: f.authorization.refund_payload, ..row }, &after, 10).is_none());
        // The once subject commits to the receipt digest, not its origin.
        let mut changed = row;
        changed.receipt.origin.accepted_tx_ordinal += 1;
        assert!(check(changed, &after, 10).is_none());
        let mut stale = after.clone();
        stale.current_outpoint = f.current_outpoint;
        assert!(check(row, &stale, 10).is_none());
        let mut released = after.clone();
        released.liability_floor -= 1;
        assert!(check(row, &released, 10).is_none());
        let fresh = Cursor::initial(&after);
        fresh.matches(&f, &after).unwrap();
        assert!(fresh.matches(&after, &after).is_none());
        assert!(check_debit(&f, &after, event, &[row], &Aux::new(), None, &tx, &entries, 10).is_none());
    }

    #[test]
    fn poster_return_uses_two_original_legs_but_one_receipt_and_one_refund_output() {
        let (f, mut tx, entries, _) = fixture(&[18; PUBKEY_BYTES]);
        let receipt = AcceptedMaterial {
            origin: AcceptedOrigin {
                accepted_tx_ordinal: f.funding_origin.accepted_tx_ordinal + 1,
                carrier_transaction: NativeHash64([15; 64]),
                ..f.funding_origin
            },
            digest: Digest([17; 64]),
        };
        tx.payload.truncate(3);
        tx.payload.extend(borsh::to_vec(&(2u16, 1u16, 12u8, f.assignment, None::<CaseId>, [receipt].as_slice())).unwrap());
        tx.outputs[0] = crate::tx::TransactionOutput::new(125, entries[0].script_public_key.clone());
        tx.outputs[1].value = 50;
        tx.finalize();
        let event = at(&f, &tx);
        let mut after = f.clone();
        after.current_outpoint = Some(NativeOutpoint { transaction: event.origin.carrier_transaction, index: 1 });
        after.last_settlement = Some(event);
        after.worker_reserve = 0;
        for leg in [&mut after.worker, &mut after.surplus] {
            leg.refunded = leg.initial;
            leg.remaining = 0;
        }
        let mut aux = Aux::new();
        let mut make = |source_leg, amount, ordinal| {
            payment(
                &mut aux,
                &f,
                event,
                &AssignmentAuthorizedDueV2 {
                    source_leg,
                    kind: Leg::Refund,
                    amount,
                    party: f.authorization.payer,
                    recipient: f.authorization.refund_payload,
                    receipt,
                },
                ordinal,
            )
        };
        let worker = make(0, 100, 0);
        let surplus = make(3, 25, 1);
        let check = |rows: &[AssignmentSettlementRow]| check_debit(&f, &after, event, rows, &aux, None, &tx, &entries, 10);
        let mut paid = Paid::default();
        paid.add(surplus).unwrap();
        paid.add(worker).unwrap();
        paid.visit(|rows| {
            assert_eq!(rows, &[worker, surplus]);
            check(rows)
        })
        .unwrap();
        assert!(check(&[worker]).is_none());
        assert!(check(&[worker, worker]).is_none());
        assert!(check(&[worker, AssignmentSettlementRow { receipt: f.reservation, ..surplus }]).is_none());
        assert!(check(&[worker, AssignmentSettlementRow { debit: after.current_outpoint.unwrap(), ..surplus }]).is_none());
        assert!(Paid::default().add(AssignmentSettlementRow { leg: Leg::CapitalReturn, ..worker }).is_none());
        assert!(Paid::default().add(AssignmentSettlementRow { leg: Leg::Burn, ..worker }).is_none());
    }
}
