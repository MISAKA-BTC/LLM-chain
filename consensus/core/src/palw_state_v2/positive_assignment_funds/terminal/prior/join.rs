//! The J cursor follows the original payer, including after retirement.
//! Only a selected nonempty service spend can move it before closure.
use super::*;
use crate::palw_positive_assignment_funds_v2::relay_registered_before_funding_v2;
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentRoleV2,
        funding_relay_rows::FundingRelayBindingV2,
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
        spends: &mut Spends<'_>,
        provider: PrincipalId,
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
            // Closure retains the original J package. Every intermediate
            // one is borrowed from its actual post-debit image instead.
            let prefix = spends.prefix;
            let selected = &prefix.kernel_route_state_v1()?.aux;
            let mut active = selected;
            let mut spend = |group: &[AssignmentSettlementRow]| {
                let at = group.first()?.origin;
                let spends::Event { prior, post, after_aux, a, carrier, payload } = spends.reopen(group)?;
                let before = &carrier.prefix_state().ok()?.kernel_route_state_v1()?.aux;
                retained_pair(active, before, cursor.current, true)?;
                // A retained package cannot disappear and later reappear.
                let original = cursor.current == account.original;
                let retained = original
                    || selected.contains_key(&(
                        KERNEL_AUX_TABLE,
                        NativeRowKey::FundingRelayCustody { funding: cursor.current, purpose }.encode(),
                    ));
                retained_pair(before, after_aux, cursor.current, retained)?;
                if !original {
                    retained_pair(before, selected, cursor.current, false)?;
                }
                let NativeRowBody::AssignmentProverFunding(old) = prior.read(key).ok()??.body else { return None };
                let NativeRowBody::AssignmentProverFunding(after) = post.read(key).ok()??.body else { return None };
                cursor.matches(&old, account, at)?;
                if f.consent != old.consent
                    || f.payer_signature != old.payer_signature
                    || f.payer_key != old.payer_key
                    || f.funding_origin != old.funding_origin
                {
                    return None;
                }
                let case = a.use_row.map(|u| u.case);
                let next = cursor.debit(&old, payload, group, case, carrier.transaction(), carrier.entries(), carrier.fee())?;
                next.check_rotation(&prior, &post, &a.assignment, &old, refund_before)?;
                next.reconcile(old, &after)?;
                active = after_aux;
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
            retained_pair(active, selected, cursor.current, true)?;
        }
        cursor.matches(&f, account, account.close.origin)
    }
}

// Keep the entire registration and binding, not only the signed body
// identifier. A spent historical pair may have been pruned together;
// neither a substituted lease nor a missing half is acceptable.
fn retained_pair(origin: &Aux, later: &Aux, funding: NativeOutpoint, live: bool) -> Option<()> {
    let purpose = Purpose::ProverJoin;
    let bound = origin.get(&(KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode()))?;
    settlement::archive::retained_relay(origin, later, funding, purpose, bound, live).ok()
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
        refund_before: u64,
    ) -> Option<()> {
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
        let pair = |rows: &PositiveRowsV2<'_>, funding| spends::relay(rows, funding, purpose);
        let (previous, hold) = pair(prior, funding)?;
        let (r, mut c) = pair(prior, self.current)?;
        if c.binding.is_some()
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
        (r == auth && c == bound).then_some(())
    }

    // Replay the same protected-leg debit as a full settlement, but
    // consume only the service due earned before this partial. Compare
    // the whole row so a coincident refund, burn or lease change cannot
    // hide behind an unchanged total or an eventual closure balance.
    fn reconcile(&self, mut old: AssignmentProverFundingRow, after: &AssignmentProverFundingRow) -> Option<()> {
        use crate::palw_positive_assignment_funds_v2::{AssignmentLegDebitV2, debit_assignment_leg_v2};
        let paid = self.paid.checked_sub(old.fee.paid).filter(|n| *n != 0)?;
        old.earned_service_due = old.earned_service_due.checked_sub(paid)?;
        old.fee =
            debit_assignment_leg_v2(old.fee, AssignmentLegDebitV2 { paid, ..Default::default() }, old.earned_service_due).ok()?;
        old.current_outpoint = Some(self.current);
        old.last_settlement = Some(self.last?);
        (&old == after).then_some(())
    }

    fn matches(&self, f: &AssignmentProverFundingRow, a: &Account<'_>, at: AcceptedOrigin) -> Option<()> {
        f.validate_shape().ok()?;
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
            && f.earned_service_due == unpaid_fixed(a, at, self.paid)?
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
        for row in group {
            if row.origin != at
                || row.debit != self.current
                || row.leg != AssignmentSettlementLegV2::ServiceFee
                || row.funding != AssignmentSettlementFundingV2::Prover(f.consent.prover)
            {
                return None;
            }
            spend.pay(&row.recipient.0, row.amount).ok()?;
        }
        settlement::receipts::ordered(
            tx.payload.strip_prefix(&[1, 0, 176])?,
            f.assignment,
            case,
            group.iter().map(|row| Ok((row.leg, row.receipt))),
        )
        .ok()?;
        if spend.paid() > f.earned_service_due {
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
    fn personal_rotation_requires_the_exact_live_lease_and_rejects_half_pruned_pairs() {
        let (_, _, f) = posting::tests::retired_join();
        let purpose = Purpose::ProverJoin;
        let funding = f.original_outpoint;
        let auth = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode());
        let custody = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode());
        let initial = Aux::from([(auth.clone(), vec![7]), (custody.clone(), vec![8])]);
        retained_pair(&initial, &initial, funding, true).unwrap();
        for key in [auth, custody] {
            let mut changed = initial.clone();
            changed.insert(key.clone(), vec![9]);
            assert!(retained_pair(&initial, &changed, funding, true).is_none());
            assert!(retained_pair(&initial, &changed, funding, false).is_none());
            changed.remove(&key);
            assert!(retained_pair(&initial, &changed, funding, false).is_none());
        }
        assert!(retained_pair(&initial, &Aux::new(), funding, true).is_none());
        retained_pair(&initial, &Aux::new(), funding, false).unwrap();
    }

    #[test]
    fn second_join_payment_uses_only_the_remaining_earned_service_and_keeps_the_original_lease() {
        let (_, _, f) = posting::tests::retired_join();
        let debit = |ordinal: u8| {
            let transaction = NativeHash64([ordinal; 64]);
            let origin = AcceptedOrigin { carrier_transaction: transaction, accepted_tx_ordinal: ordinal.into(), ..f.funding_origin };
            Cursor {
                current: NativeOutpoint { transaction, index: 1 },
                last: Some(AcceptedMaterial { origin, digest: Digest([ordinal; 64]) }),
                paid: u64::from(ordinal - 7),
            }
        };
        let advance = |before: &AssignmentProverFundingRow, cursor: &Cursor| {
            let mut after = before.clone();
            after.earned_service_due -= 1;
            after.fee.paid += 1;
            after.fee.remaining -= 1;
            after.last_settlement = cursor.last;
            after.current_outpoint = Some(cursor.current);
            after
        };
        let first = debit(8);
        let second = debit(9);
        let once = advance(&f, &first);
        let twice = advance(&once, &second);
        first.reconcile(f.clone(), &once).unwrap();
        second.reconcile(once.clone(), &twice).unwrap();
        assert!(first.reconcile(once.clone(), &once).is_none());
        assert!(debit(10).reconcile(twice.clone(), &twice).is_none());
        let mut shifted = twice.clone();
        shifted.earned_service_due = 1;
        assert!(second.reconcile(once.clone(), &shifted).is_none());
        shifted = twice.clone();
        shifted.reservation.digest.0[0] ^= 1;
        assert!(second.reconcile(once.clone(), &shifted).is_none());
        // Preserve the total while moving one sompi away from capital.
        shifted = twice;
        shifted.capital.remaining -= 1;
        shifted.capital.refunded += 1;
        shifted.liability_floor -= 1;
        shifted.fee.remaining += 1;
        shifted.fee.paid -= 1;
        assert!(second.reconcile(once, &shifted).is_none());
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
