//! The J cursor follows the original payer, including after retirement.
//! Only a selected nonempty service spend can move it before closure.
use super::*;
use crate::palw_positive_assignment_funds_v2::relay_registered_before_funding_v2;
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentRoleV2,
        funding_relay_rows::FundingRelayBindingV2,
        journal::{ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, AssignmentJournalRecordViewV2},
        rows::{AssignmentProverFundingRow, AssignmentRow},
    },
    rows::{AcceptedOrigin, BalanceLeg},
};

// One admission and at most one retention confirmation per original J.
// Keep only their global service ordinals, not another copy of the journal.
#[derive(Default)]
pub(super) struct Paid {
    first: Option<u64>,
    second: Option<u64>,
}

impl Paid {
    pub(super) fn add(&mut self, ordinal: u64) -> Option<()> {
        match self.first {
            None => self.first = Some(ordinal),
            Some(n) if n != ordinal && self.second.is_none() => {
                self.first = Some(n.min(ordinal));
                self.second = Some(n.max(ordinal));
            }
            _ => return None,
        }
        Some(())
    }

    pub(super) fn check(
        self,
        account: &Account<'_>,
        rows: &PositiveRowsV2<'_>,
        journal: Journal<'_>,
        provider: PrincipalId,
        max_payload: u64,
        refund_before: u64,
    ) -> Option<()> {
        let purpose = Purpose::ProverJoin;
        let NativeRowBody::FundingRelayAuthorization(auth) =
            rows.read(NativeRowKey::FundingRelayAuthorization { funding: account.current, purpose }).ok()??.body
        else {
            return None;
        };
        let prover = auth.terms.payer_bond;
        let assignment = account.assignment;
        let key = NativeRowKey::AssignmentProverFunding { assignment, prover };
        let NativeRowBody::AssignmentProverFunding(f) = rows.read(key).ok()??.body else { return None };
        let read = |ordinal| {
            let row = NativeRowKey::AssignmentSettlement {
                assignment,
                ordinal,
                party: provider,
                leg: AssignmentSettlementLegV2::ServiceFee,
            };
            let NativeRowBody::AssignmentSettlement(r) = rows.read(row).ok()??.body else { return None };
            (r.funding == AssignmentSettlementFundingV2::Prover(prover)).then_some(r)
        };
        let mut cursor = Cursor { current: account.original, last: None, paid: 0 };
        if let Some(ordinal) = self.first {
            let first = read(ordinal)?;
            let NativeRowBody::FundingRelayAuthorization(initial) =
                rows.read(NativeRowKey::FundingRelayAuthorization { funding: account.original, purpose }).ok()??.body
            else {
                return None;
            };
            let mut active = initial.material;
            let mut spend = |group: &[AssignmentSettlementRow]| {
                let at = group.first()?.origin;
                let controls = journal.admissions().1;
                // Physical control order, not the little-endian row key order.
                let i = controls.partition_point(|c| precedes(c.carriage().origin(), at));
                let record = controls.get(i)?;
                let ordinal = u64::try_from(i).ok()?.checked_add(1)?;
                let frame = NativeRowKey::AssignmentJournalFrame { assignment, ordinal };
                let NativeRowBody::AssignmentJournalFrame(frame) = rows.read(frame).ok()??.body else { return None };
                let limit = max_payload.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)?;
                let data = AssignmentJournalRecordViewV2::decode(record.raw(), limit).ok()?;
                if frame.header.kind != AssignmentJournalEventKindV2::Settlement || frame.header.origin != at || data.frame() != frame
                {
                    return None;
                }
                let (boundary, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(&data, max_payload).ok()?;
                let carrier = record.carriage();
                let before = carrier.prefix_state().ok()?;
                if carrier.origin() != at
                    || boundary.selected_parent.0 != carrier.selected_parent().as_bytes()
                    || carrier.selected_parent() != before.last_point()?.block
                    || boundary.pre_event_root.0 != before.state_root().as_bytes()
                    || carrier.transaction().payload.strip_prefix(&[1, 0, 176])? != body
                {
                    return None;
                }
                boundary.check_populated_data(carrier.transaction(), carrier.entries(), carrier.fee()).ok()?;
                let prior = PositiveRowsV2::new(before);
                let a = prior.assignment(assignment).ok()?;
                frame.append_to(Some(&a.journal), a.journal.retention_until_daa).ok()?;
                let NativeRowBody::AssignmentProverFunding(old) = prior.read(key).ok()??.body else { return None };
                cursor.matches(&old, account, at)?;
                if f.consent != old.consent
                    || f.payer_signature != old.payer_signature
                    || f.payer_key != old.payer_key
                    || f.funding_origin != old.funding_origin
                {
                    return None;
                }
                let case = a.use_row.map(|u| u.case);
                let next = cursor.debit(&old, frame.payload, group, case, carrier.transaction(), carrier.entries(), carrier.fee())?;
                // Reopen the bound package before the very next control.
                // It might no longer be live at closure after a second debit.
                let following = controls.get(i.checked_add(1)?);
                let later;
                let post = if let Some(next_control) = following {
                    later = PositiveRowsV2::new(next_control.carriage().prefix_state().ok()?);
                    &later
                } else {
                    rows
                };
                active = next.check_rotation(&prior, post, &a.assignment, &old, active, refund_before)?;
                cursor = next;
                Some(())
            };
            if let Some(n) = self.second {
                let second = read(n)?;
                if first.origin == second.origin {
                    spend(&[first, second])?;
                } else {
                    spend(&[first])?;
                    spend(&[second])?;
                }
            } else {
                spend(&[first])?;
            }
            if active != auth.material {
                return None;
            }
        }
        cursor.matches(&f, account, account.close.origin)
    }
}

struct Cursor {
    current: NativeOutpoint,
    last: Option<AcceptedMaterial>,
    paid: u64,
}

impl Cursor {
    // The accepted registration owns the signatures. Reopen their
    // literal material and binding on both prefixes; do not count the
    // same native verification again as a billable fixed service.
    #[inline(never)]
    fn check_rotation(
        &self,
        prior: &PositiveRowsV2<'_>,
        post: &PositiveRowsV2<'_>,
        a: &AssignmentRow,
        old: &AssignmentProverFundingRow,
        active: AcceptedMaterial,
        refund_before: u64,
    ) -> Option<AcceptedMaterial> {
        let purpose = Purpose::ProverJoin;
        let at = self.last?.origin;
        let funding = old.current_outpoint?;
        let NativeRowBody::AssignmentRole(role) = prior
            .read(NativeRowKey::AssignmentRole {
                assignment: old.assignment,
                role: AssignmentRoleV2::Prover,
                bond: old.consent.prover,
            })
            .ok()??
            .body
        else {
            return None;
        };
        let pair = |rows: &PositiveRowsV2<'_>, funding| {
            let NativeRowBody::FundingRelayAuthorization(r) =
                rows.read(NativeRowKey::FundingRelayAuthorization { funding, purpose }).ok()??.body
            else {
                return None;
            };
            let NativeRowBody::FundingRelayCustody(c) = rows.read(NativeRowKey::FundingRelayCustody { funding, purpose }).ok()??.body
            else {
                return None;
            };
            Some((r, c))
        };
        let (previous, hold) = pair(prior, funding)?;
        let (r, mut c) = pair(prior, self.current)?;
        if previous.material != active
            || c.binding.is_some()
            || !relay_registered_before_funding_v2(c.material.origin, at)
            || r.payer_key != old.payer_key
            || r.terms.expected_amount != old.initial_locked.checked_sub(self.paid)?
        {
            return None;
        }
        crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2::check_join_rotation_at_cursor_v2(
            a,
            &role,
            old,
            &r.terms,
            r.origin,
            r.policy.rollback_margin_daa,
            (&previous, &hold),
            Some(refund_before),
        )
        .ok()?;
        let (auth, bound) = pair(post, self.current)?;
        c.binding = Some(FundingRelayBindingV2 {
            origin: at,
            original_funding: old.original_outpoint,
            predecessor: Some(funding),
            original_contract: old.consent.id(),
            reservation: crate::palw_positive_assignment_funds_v2::assignment_relay_rotation_reservation_v2(
                at,
                old.reservation,
                c.reservation,
            ),
        });
        c.check_pair(&r).ok()?;
        (r == auth && c == bound).then_some(r.material)
    }

    fn matches(&self, f: &AssignmentProverFundingRow, a: &Account<'_>, at: AcceptedOrigin) -> Option<()> {
        f.validate_shape().ok()?;
        let earned = a
            .service
            .iter()
            .filter(|u| precedes(u.proof.origin, at) || u.proof.origin == at && at == a.close.origin)
            .try_fold(0u64, |n, u| n.checked_add(u.amount))?;
        let pristine = |l: BalanceLeg| l.remaining == l.initial;
        (f.assignment == a.assignment
            && f.original_outpoint == a.original
            && f.current_outpoint == Some(self.current)
            && f.initial_locked == a.initial
            && f.reservation == a.reservation
            && f.liability == a.liability
            && f.consent.id() == a.contract
            && f.last_settlement == self.last
            && f.fee.initial == a.legs[1].initial
            && f.fee.paid == self.paid
            && f.fee.remaining == f.fee.initial.checked_sub(self.paid)?
            && f.earned_service_due == earned.checked_sub(self.paid)?
            && f.capital == a.legs[2]
            && f.surplus == a.legs[3]
            && pristine(f.capital)
            && pristine(f.surplus)
            && f.liability_floor == f.capital.initial
            && f.liability_floor > 0)
            .then_some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn debit(
        &self,
        f: &AssignmentProverFundingRow,
        event: AcceptedMaterial,
        group: &[AssignmentSettlementRow],
        case: Option<misaka_palw_positive_contract::identity::CaseId>,
        tx: &Transaction,
        entries: &[UtxoEntry],
        fee: u64,
    ) -> Option<Self> {
        let at = event.origin;
        let owner = kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes();
        let created = self.last.map_or(f.funding_origin, |m| m.origin);
        if !crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(created, at)
            || tx.id().as_bytes() != at.carrier_transaction.0
            || !tx.id_is_current()
            || group.is_empty()
            || group.len() > 2
            || !conditional::locked_input(
                tx,
                entries,
                native_assignment_outpoint_v2(self.current),
                created,
                f.remaining().ok()?,
                &owner,
            )
        {
            return None;
        }
        let mut spend = conditional::Spend::new(tx);
        let mut receipts = [event; 2];
        for (index, row) in group.iter().enumerate() {
            if row.origin != at
                || row.debit != self.current
                || row.leg != AssignmentSettlementLegV2::ServiceFee
                || row.funding != AssignmentSettlementFundingV2::Prover(f.consent.prover)
            {
                return None;
            }
            spend.pay(&row.recipient.0, row.amount).ok()?;
            receipts[index] = row.receipt;
        }
        let body = (2u16, 1u16, 12u8, f.assignment, case, &receipts[..group.len()]);
        if spend.paid() > f.earned_service_due || !crate::palw_positive_funding_relay_v2::canonical_equal(&body, tx.payload.get(3..)?)
        {
            return None;
        }
        let paid = self.paid.checked_add(spend.paid())?;
        let tail = spend.finish(entries.iter().map(|e| e.amount), &owner, 0, 0).ok()?;
        if tail.gross_fee != fee || tail.continued != f.initial_locked.checked_sub(paid)? {
            return None;
        }
        Some(Self {
            current: NativeOutpoint { transaction: at.carrier_transaction, index: tail.continuation? },
            paid,
            last: Some(event),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{TransactionInput, TransactionOutput},
    };
    use misaka_palw_positive_contract::{identity::CaseId, rows::NativeHash64};

    #[test]
    fn two_join_units_follow_global_service_ordinals_without_reset_or_wrap() {
        let mut paid = Paid::default();
        paid.add(256).unwrap();
        paid.add(254).unwrap();
        assert_eq!((paid.first, paid.second), (Some(254), Some(256)));
        assert!(paid.add(255).is_none());
        let mut paid = Paid::default();
        paid.add(u64::MAX).unwrap();
        assert!(paid.add(u64::MAX).is_none());
    }

    #[test]
    fn retired_join_partial_preserves_capital_and_returns_only_the_unpaid_cursor() {
        let (a, role, f) = posting::tests::retired_join();
        let original = f.original_outpoint;
        let cursor = Cursor { current: original, paid: 0, last: None };
        let recipient = Digest(kaspa_hashes::blake2b_512_address_payload(&a.worker_key).as_bytes());
        let worker = principal(&a.worker_key);
        let refund = Digest(kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes());
        let receipt = role.admission;
        let spk = p2pkh_mldsa87_spk(&refund.0);
        let mut payload = vec![1, 0, 176];
        payload.extend(borsh::to_vec(&(2u16, 1u16, 12u8, a.id(), None::<CaseId>, [receipt].as_slice())).unwrap());
        let mut tx = Transaction::new(
            0,
            vec![TransactionInput::new(native_assignment_outpoint_v2(original), vec![], 0, 1)],
            vec![TransactionOutput::new(2, p2pkh_mldsa87_spk(&recipient.0)), TransactionOutput::new(18, spk.clone())],
            0,
            crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload,
        );
        let entries = [UtxoEntry::new(20, spk, role.origin.accepted_daa, false)];
        let at = AcceptedOrigin {
            accepted_tx_ordinal: role.origin.accepted_tx_ordinal + 1,
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            ..role.origin
        };
        let accepted = AcceptedMaterial { origin: at, digest: Digest([14; 64]) };
        let row = AssignmentSettlementRow {
            assignment: a.id(),
            funding: AssignmentSettlementFundingV2::Prover(role.bond),
            leg: AssignmentSettlementLegV2::ServiceFee,
            party: worker,
            ordinal: 7,
            debit: original,
            recipient,
            amount: 2,
            receipt,
            once: AcceptedMaterial { origin: at, digest: Digest(subject(a.id(), receipt, worker)) },
            origin: at,
        };
        let debit = |r, fee| cursor.debit(&f, accepted, &[r], None, &tx, &entries, fee);
        let next = debit(row, 0).unwrap();
        assert_eq!((next.current.index, next.current.transaction, next.paid), (1, at.carrier_transaction, 2));
        assert!(debit(AssignmentSettlementRow { debit: role.bond, ..row }, 0).is_none());
        assert!(debit(AssignmentSettlementRow { receipt: accepted, ..row }, 0).is_none());
        assert!(debit(AssignmentSettlementRow { recipient: refund, ..row }, 0).is_none());
        assert!(debit(row, 1).is_none());
        tx.outputs[1].value -= 1;
        tx.finalize();
        let altered = AcceptedOrigin { carrier_transaction: NativeHash64(tx.id().as_bytes()), ..at };
        assert!(
            cursor
                .debit(
                    &f,
                    AcceptedMaterial { origin: altered, ..accepted },
                    &[AssignmentSettlementRow { origin: altered, ..row }],
                    None,
                    &tx,
                    &entries,
                    1
                )
                .is_none()
        );

        let mut after = f.clone();
        after.fee.paid = 2;
        after.fee.remaining -= 2;
        after.earned_service_due = 0;
        after.current_outpoint = Some(next.current);
        after.last_settlement = Some(accepted);
        let close = AcceptedMaterial {
            origin: AcceptedOrigin {
                accepted_tx_ordinal: at.accepted_tx_ordinal + 2,
                carrier_transaction: NativeHash64([19; 64]),
                ..at
            },
            digest: Digest([20; 64]),
        };
        let service = [Unit {
            account: original,
            purpose: 0,
            id: receipt.digest,
            party: worker,
            recipient,
            amount: 2,
            proof: receipt,
            position: 1,
        }];
        let account = Account {
            assignment: a.id(),
            purpose: Purpose::ProverJoin,
            original,
            current: next.current,
            contract: f.consent.id(),
            reservation: f.reservation,
            liability: f.liability,
            owner: f.consent.payer,
            refund,
            initial: f.initial_locked,
            legs: [BalanceLeg { initial: 0, remaining: 0, paid: 0, refunded: 0, burned: 0 }, after.fee, after.capital, after.surplus],
            service: &service,
            burn: [0; 4],
            outcome: Outcome::Failure,
            close,
        };
        cursor.matches(&f, &account, at).unwrap();
        next.matches(&after, &account, close.origin).unwrap();
        let issued = Issued::from([(0, receipt.digest.0)]);
        assert_eq!(account.distributions(&issued).unwrap().outputs, [(refund, 18)]);
        assert!(account.distributions(&Issued::new()).is_none());
        let mut changed = after.clone();
        changed.liability_floor -= 1;
        assert!(next.matches(&changed, &account, close.origin).is_none());
        changed = after.clone();
        changed.last_settlement.as_mut().unwrap().digest = receipt.digest;
        assert!(next.matches(&changed, &account, close.origin).is_none());
        changed = after;
        changed.earned_service_due = 1;
        assert!(next.matches(&changed, &account, close.origin).is_none());

        // A retention confirmation after the partial payment creates
        // only its own due. It cannot increase the earlier spend's budget.
        let confirmation = AcceptedMaterial {
            origin: AcceptedOrigin {
                accepted_tx_ordinal: at.accepted_tx_ordinal + 1,
                carrier_transaction: NativeHash64([18; 64]),
                ..at
            },
            digest: Digest([21; 64]),
        };
        let both = [service[0], Unit { purpose: 1, amount: 1, proof: confirmation, position: 3, ..service[0] }];
        let retained = Account { service: &both, ..account };
        cursor.matches(&f, &retained, at).unwrap();
        next.matches(&changed, &retained, close.origin).unwrap();
        assert_eq!(retained.distributions(&issued).unwrap().outputs, [(recipient, 1), (refund, 17)]);
    }
}
