//! Rebuild the monetary inputs of the fixed closing slots. Neither the
//! transaction nor a prior full-payment slot can choose an account's owner,
//! monetary split, service price, or worker disposition.
use super::*;
use crate::palw_positive_rows_v2::{PositiveRowErrorV2, assignment::PositiveAssignmentRowsV2, restore::visit_assigned_sources_v2};
use misaka_palw_positive_contract::{identity::principal, rows::FundingRow};

const EMPTY: BalanceLeg = BalanceLeg { initial: 0, paid: 0, burned: 0, remaining: 0, refunded: 0 };

fn poster<'a>(
    f: &AssignmentFundingRow,
    contract: Digest,
    close: AcceptedMaterial,
    outcome: Outcome,
    service: &'a [Unit],
) -> Option<Account<'a>> {
    Some(Account {
        assignment: f.assignment,
        purpose: Purpose::PosterA,
        original: f.original_outpoint,
        current: f.current_outpoint?,
        contract,
        reservation: f.reservation,
        liability: f.liability,
        owner: f.authorization.payer,
        refund: f.authorization.refund_payload,
        initial: f.initial_locked,
        legs: [f.worker, f.fee, f.capital, f.surplus],
        service,
        burn: [0; 4],
        outcome,
        close,
    })
}

fn case_units(
    state: &PalwChainStateV2,
    rooted: &PositiveAssignmentRowsV2,
    archive: &NativeCommittedAssignedCaseV2,
    source: &FundingRow,
    count: u64,
) -> Option<Vec<Unit>> {
    use super::super::super::positive_assignment_case::source::closing_source_due_v2;
    let n = usize::try_from(count).ok()?;
    if n > archive.records().len() || count > archive.material().native_preimages.source_policy.max_responses {
        return None;
    }
    let party = principal(&rooted.assignment.worker_key);
    let recipient = Digest(kaspa_hashes::blake2b_512_address_payload(&rooted.assignment.worker_key).as_bytes());
    // Receipt keys are ordered by source. Resolve each literal first response
    // at its accepted journal index, including those paid before closure.
    let mut pending = BTreeMap::new();
    visit_assigned_sources_v2(&state.kernel_route_state_v1()?.aux, &rooted.use_row?, party, |row, _| {
        if pending.len() >= n || pending.insert(row.response.digest.0, *row).is_some() {
            return Err(PositiveRowErrorV2::InconsistentLinks);
        }
        Ok(())
    })
    .ok()?;
    if pending.len() != n {
        return None;
    }
    let mut units = Vec::new();
    units.try_reserve_exact(n).ok()?;
    for (index, record) in archive.records().iter().enumerate() {
        let Some(row) = pending.remove(&record.carriage().origin().carrier_transaction.0) else { continue };
        let position = u64::try_from(index).ok()?;
        units.push(Unit {
            account: source.original_outpoint,
            purpose: prior::FIRST_RESPONSE,
            id: row.response.digest,
            party,
            recipient,
            amount: closing_source_due_v2(archive, position, &row)?,
            proof: row.response,
            position,
        });
    }
    pending.is_empty().then_some(units)
}

impl History<'_> {
    pub(super) fn services(
        &self,
        rooted: &PositiveAssignmentRowsV2,
        window: Window,
        case: Option<(&FundingRow, u64)>,
    ) -> Option<Vec<Vec<Unit>>> {
        let mut units = Vec::new();
        units.try_reserve_exact(self.fixed.entries.len().checked_add(usize::from(case.is_some()))?).ok()?;
        for (i, original) in self.fixed.entries.iter().enumerate() {
            let (first, retained) = original.measured.earned(window)?;
            let mut fixed = Vec::new();
            fixed.try_reserve_exact(1 + usize::from(retained.is_some())).ok()?;
            fixed.push(first);
            fixed.extend(retained);
            units.push(fixed);
            if i == 0
                && let Some((source, count)) = case
            {
                units.push(case_units(self.prefix, rooted, self.consumed?, source, count)?);
            }
        }
        Some(units)
    }

    pub(super) fn accounts<'a>(
        &self,
        rooted: &PositiveAssignmentRowsV2,
        case: Option<&FundingRow>,
        outcome: Outcome,
        units: &'a [Vec<Unit>],
    ) -> Option<Vec<Account<'a>>> {
        let mut accounts = Vec::new();
        accounts.try_reserve_exact(units.len()).ok()?;
        let mut services = units.iter();
        let assignment = rooted.assignment.id();
        let close = self.close;
        accounts.push(poster(&rooted.funding, rooted.assignment.bundle.id(), close, outcome, services.next()?)?);
        let rows = PositiveRowsV2::new(self.prefix);
        if let Some(f) = case {
            let NativeRowBody::Case(c) = rows.read(NativeRowKey::Case(f.consent.case)).ok()??.body else { return None };
            accounts.push(Account {
                assignment,
                purpose: Purpose::CaseC,
                original: f.original_outpoint,
                current: f.current_outpoint?,
                contract: f.consent.id().0,
                reservation: c.reservation,
                liability: f.liability,
                owner: f.consent.payer,
                refund: f.consent.refund_payload,
                initial: f.initial_locked,
                legs: [EMPTY, f.fee, f.capital, f.surplus],
                service: services.next()?,
                burn: [0; 4],
                outcome,
                close,
            });
        }
        for original in self.fixed.entries.iter().skip(1) {
            let funding = original.measured.original;
            let purpose = Purpose::ProverJoin;
            // The initial R is still required for each retired J. The current
            // R and the independently ordered controls are checked at close.
            let NativeRowBody::FundingRelayAuthorization(auth) =
                rows.read(NativeRowKey::FundingRelayAuthorization { funding, purpose }).ok()??.body
            else {
                return None;
            };
            let prover = auth.terms.payer_bond;
            let NativeRowBody::AssignmentProverFunding(f) =
                rows.read(NativeRowKey::AssignmentProverFunding { assignment, prover }).ok()??.body
            else {
                return None;
            };
            if f.original_outpoint != funding || f.consent.prover != prover {
                return None;
            }
            accounts.push(Account {
                assignment,
                purpose,
                original: funding,
                current: f.current_outpoint?,
                contract: f.consent.id(),
                reservation: f.reservation,
                liability: f.liability,
                owner: f.consent.payer,
                refund: auth.terms.refund_payload,
                initial: f.initial_locked,
                legs: [EMPTY, f.fee, f.capital, f.surplus],
                service: services.next()?,
                burn: [0; 4],
                outcome,
                close,
            });
        }
        services.next().is_none().then_some(accounts)
    }
}

impl Account<'_> {
    // Under the currently available originals no additional burn can be
    // authorized. A full spend pays exactly the unpaid worker/service legs
    // and returns every other remaining sompi on its original ledger leg.
    pub(super) fn final_legs(&self) -> Option<[BalanceLeg; 4]> {
        use crate::palw_positive_assignment_funds_v2::{AssignmentLegDebitV2, debit_assignment_leg_v2};
        if self.burn != [0; 4] || matches!(self.outcome, Outcome::Pending) {
            return None;
        }
        let earned = self.service.iter().try_fold(0u64, |n, u| n.checked_add(u.amount))?;
        let mut legs = self.legs;
        for (i, leg) in legs.iter_mut().enumerate() {
            let paid = match i {
                0 if matches!(self.outcome, Outcome::Success(_)) => leg.remaining,
                1 => earned.checked_sub(leg.paid)?,
                _ => 0,
            };
            let debit = AssignmentLegDebitV2 { paid, refunded: leg.remaining.checked_sub(paid)?, burned: 0 };
            *leg = debit_assignment_leg_v2(*leg, debit, 0).ok()?;
        }
        Some(legs)
    }

    // Only cursor, outstanding floors and balances may change. Start
    // from the exact pre-debit body so that even the payer authorization,
    // quote and funding origin are compared after the final spend.
    fn settled_body(&self, mut original: NativeRowBody, accepted: AcceptedMaterial) -> Option<NativeRowBody> {
        let [worker, fee, capital, surplus] = self.final_legs()?;
        let (input, before) = match (&mut original, self.purpose) {
            (NativeRowBody::AssignmentFunding(f), Purpose::PosterA) => {
                let before = [f.worker, f.fee, f.capital, f.surplus];
                f.worker = worker;
                f.fee = fee;
                f.capital = capital;
                f.surplus = surplus;
                f.worker_reserve = 0;
                f.earned_service_due = 0;
                f.liability_floor = 0;
                f.last_settlement = Some(accepted);
                (f.current_outpoint.take()?, before)
            }
            (NativeRowBody::Funding(f), Purpose::CaseC) => {
                let before = [EMPTY, f.fee, f.capital, f.surplus];
                f.fee = fee;
                f.capital = capital;
                f.surplus = surplus;
                f.last_settlement = Some(accepted);
                (f.current_outpoint.take()?, before)
            }
            (NativeRowBody::AssignmentProverFunding(f), Purpose::ProverJoin) => {
                let before = [EMPTY, f.fee, f.capital, f.surplus];
                f.fee = fee;
                f.capital = capital;
                f.surplus = surplus;
                f.earned_service_due = 0;
                f.liability_floor = 0;
                f.last_settlement = Some(accepted);
                (f.current_outpoint.take()?, before)
            }
            _ => return None,
        };
        original.validate_shape().ok()?;
        (input == self.current && before == self.legs).then_some(original)
    }

    pub(super) fn check_settled(&self, before: &PalwChainStateV2, state: &PalwChainStateV2, full: &batch::Full) -> Option<()> {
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
                if c.reservation != full.reservation {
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
        let old = PositiveRowsV2::new(before).read(key).ok()??.body;
        let actual = rows.read(key).ok()??.body;
        let (original, contract, reservation, liability, last) = match &actual {
            NativeRowBody::AssignmentFunding(f) => {
                (f.original_outpoint, self.contract, f.reservation, f.liability, f.last_settlement?)
            }
            NativeRowBody::Funding(f) => (f.original_outpoint, f.consent.id().0, full.reservation, f.liability, f.last_settlement?),
            NativeRowBody::AssignmentProverFunding(f) => {
                (f.original_outpoint, f.consent.id(), f.reservation, f.liability, f.last_settlement?)
            }
            _ => return None,
        };
        (original == self.original
            && contract == self.contract
            && reservation == full.reservation
            && liability == full.liability
            && last.origin == full.origin
            && self.settled_body(old, last)? == actual)
            .then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::identity::PUBKEY_BYTES;

    #[test]
    fn closure_binds_the_original_lease_and_last_selected_frame_even_with_identical_outputs() {
        use misaka_palw_positive_contract::assignment::rows::AssignmentJournalHeadRow;
        let (f, ..) = fixture(&[17; PUBKEY_BYTES]);
        let mut close = f.reservation;
        close.origin.accepted_tx_ordinal += 1;
        let head = AssignmentJournalHeadRow {
            assignment: f.assignment,
            next_ordinal: 1,
            last_frame: Digest([1; 64]),
            origin: f.funding_origin,
            retention_until_daa: 20,
        };
        let window = Window::new(10, 20, 10, 5, 20, 10, 9).unwrap();
        let mut accounts = [poster(&f, f.authorization.quote, close, Outcome::Failure, &[]).unwrap()];
        let frozen = batch::Frozen {
            payments: vec![accounts[0].distributions(&Issued::new()).unwrap()],
            issued: vec![Issued::new()],
            ordinals: Default::default(),
            worker: f.authorization.payer,
        };
        let capture = |head, accounts: &[Account<'_>]| record::Closure::capture(f.reservation, head, None, window, accounts, &frozen);
        let saved = capture(head, &accounts).unwrap();
        assert!(capture(AssignmentJournalHeadRow { origin: close.origin, ..head }, &accounts).is_none());
        assert_ne!(capture(AssignmentJournalHeadRow { last_frame: Digest([2; 64]), ..head }, &accounts).unwrap(), saved);
        accounts[0].reservation.digest.0[0] ^= 1;
        assert_ne!(capture(head, &accounts).unwrap(), saved);
        assert!(capture(head, &[]).is_none());
    }

    #[test]
    fn frozen_poster_uses_original_coin_and_actual_continuation_after_partial_refund() {
        let (mut f, mut tx, mut entries, auth) = fixture(&[17; PUBKEY_BYTES]);
        let mut close = f.reservation;
        close.origin.accepted_tx_ordinal += 1;
        let due = &auth.dues[0];
        let units = [Unit {
            account: f.original_outpoint,
            purpose: 0,
            id: due.receipt.digest,
            party: due.party,
            recipient: due.recipient,
            amount: due.amount,
            proof: due.receipt,
            position: 0,
        }];
        let contract = f.authorization.quote;
        let before = poster(&f, contract, close, Outcome::Failure, &units).unwrap();
        let initial = before.distributions(&Issued::new()).unwrap();
        assert_eq!(initial.returned, 170);
        initial.check_outputs(&tx, &entries, 10).unwrap();
        let mut partial = tx.clone();
        partial.outputs[0] = crate::tx::TransactionOutput::new(125, entries[0].script_public_key.clone());
        partial.outputs[1].value = 50;
        partial.finalize();
        let coin =
            NativeOutpoint { transaction: misaka_palw_positive_contract::rows::NativeHash64(partial.id().as_bytes()), index: 1 };
        f.current_outpoint = Some(coin);
        let mut paid = close;
        paid.origin.carrier_transaction = coin.transaction;
        paid.digest = Digest(coin.transaction.0);
        f.last_settlement = Some(paid);
        f.worker_reserve = 0;
        close.origin.accepted_tx_ordinal += 1;
        f.worker.refunded = f.worker.initial;
        f.worker.remaining = 0;
        f.surplus.refunded = f.surplus.initial;
        f.surplus.remaining = 0;
        let after = poster(&f, contract, close, Outcome::Failure, &units).unwrap();
        assert_eq!(after.original, before.original);
        assert_eq!(after.current, coin);
        let payment = after.distributions(&Issued::new()).unwrap();
        assert_eq!(payment.outputs, vec![(due.recipient, 5), (f.authorization.refund_payload, 45)]);
        let final_legs = after.final_legs().unwrap();
        assert_eq!(final_legs[0].refunded, 100);
        assert_eq!((final_legs[1].paid, final_legs[1].refunded), (5, 15));
        assert_eq!(final_legs[2].refunded, 30);
        assert_eq!(final_legs[3].refunded, 25);
        assert!(final_legs.iter().all(|leg| leg.remaining == 0));
        assert!(payment.check_outputs(&tx, &entries, 10).is_none());
        tx.inputs[0].previous_outpoint = native_assignment_outpoint_v2(coin);
        tx.outputs[1].value = 45;
        tx.finalize();
        entries[0].amount = partial.outputs[1].value;
        payment.check_outputs(&tx, &entries, 10).unwrap();
        let mut last = close;
        last.origin.accepted_tx_ordinal += 1;
        last.origin.carrier_transaction = misaka_palw_positive_contract::rows::NativeHash64(tx.id().as_bytes());
        last.digest = Digest(tx.id().as_bytes());
        let settled = after.settled_body(NativeRowBody::AssignmentFunding(f.clone()), last).unwrap();
        assert!(after.settled_body(settled.clone(), last).is_none());
        let NativeRowBody::AssignmentFunding(final_row) = settled else { unreachable!() };
        assert_eq!(final_row.current_outpoint, None);
        assert_eq!(final_row.last_settlement, Some(last));
        assert_eq!(final_row.authorization, f.authorization);
        assert_eq!([final_row.worker, final_row.fee, final_row.capital, final_row.surplus], final_legs);
        assert_eq!((final_row.worker_reserve, final_row.earned_service_due, final_row.liability_floor), (0, 0, 0));
        tx.outputs[1].value = 46;
        assert!(payment.check_outputs(&tx, &entries, 9).is_none());
        f.current_outpoint = None;
        assert!(poster(&f, contract, close, Outcome::Failure, &units).is_none());
    }
}
