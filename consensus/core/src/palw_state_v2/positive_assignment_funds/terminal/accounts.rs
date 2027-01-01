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
        units.try_reserve_exact(self.phase.fixed.entries.len().checked_add(usize::from(case.is_some()))?).ok()?;
        for (i, original) in self.phase.fixed.entries.iter().enumerate() {
            let (first, retained) = original.measured.earned(window)?;
            let mut fixed = Vec::new();
            fixed.try_reserve_exact(1 + usize::from(retained.is_some())).ok()?;
            fixed.push(first);
            fixed.extend(retained);
            units.push(fixed);
            if i == 0
                && let Some((source, count)) = case
            {
                units.push(case_units(self.prefix, rooted, self.journal.case()?, source, count)?);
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
        let close = self.phase.close;
        let initial = poster(&rooted.funding, rooted.assignment.bundle.id(), close, outcome, services.next()?)?;
        if initial.unpaid_service()? != rooted.funding.earned_service_due {
            return None;
        }
        accounts.push(initial);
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
        for original in self.phase.fixed.entries.iter().skip(1) {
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
            let joined = Account {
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
            };
            if joined.unpaid_service()? != f.earned_service_due {
                return None;
            }
            accounts.push(joined);
        }
        services.next().is_none().then_some(accounts)
    }
}

impl Account<'_> {
    // Under the currently available originals no additional burn can be
    // authorized. A full spend pays exactly the unpaid worker/service legs
    // and returns every other remaining sompi on its original ledger leg.
    pub(super) fn final_legs(&self) -> Option<[BalanceLeg; 4]> {
        use crate::palw_positive_assignment_funds_v2::debit_assignment_leg_v2;
        if self.burn != [0; 4] {
            return None;
        }
        let mut legs = self.legs;
        for (leg, debit) in legs.iter_mut().zip(self.final_debits()?) {
            *leg = debit_assignment_leg_v2(*leg, debit, 0).ok()?;
            if leg.remaining != 0 {
                return None;
            }
        }
        Some(legs)
    }

    // Only cursor, outstanding floors and balances may change. Start
    // from the exact pre-debit body so that even the payer authorization,
    // quote and funding origin are compared after the final spend.
    pub(super) fn settled_body(&self, mut original: NativeRowBody, accepted: AcceptedMaterial) -> Option<NativeRowBody> {
        let [worker, fee, capital, surplus] = self.final_legs()?;
        let (input, before) = match (&mut original, self.purpose) {
            (NativeRowBody::AssignmentFunding(f), Purpose::PosterA) => {
                if fee.paid.checked_sub(f.fee.paid)? != f.earned_service_due {
                    return None;
                }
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
                if fee.paid.checked_sub(f.fee.paid)? != f.earned_service_due {
                    return None;
                }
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
        (input == self.current && before == self.legs && settlement::advances(before, [worker, fee, capital, surplus]))
            .then_some(original)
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
        close.origin.accepted_daa = 20;
        close.origin.accepted_blue_score += 1;
        close.origin.accepting_block.0[0] ^= 1;
        close.origin.carrier_transaction.0[0] ^= 1;
        close.digest.0[0] ^= 2;
        let head = AssignmentJournalHeadRow {
            assignment: f.assignment,
            next_ordinal: 1,
            last_frame: Digest([1; 64]),
            origin: f.funding_origin,
            retention_until_daa: 30,
        };
        let window = Window::new(20, 30, 10, 5, 30, 20, 19).unwrap();
        let tariff = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_signature: 1,
            per_admission_byte: 1,
            per_retained_byte_daa: 1,
            per_replay_byte: 1,
            per_utxo_write: 1,
            capital_per_retained_byte: 1,
        };
        let measured = Metadata {
            original: f.original_outpoint,
            provider: f.authorization.payer,
            recipient: f.authorization.refund_payload,
            tariff: &tariff,
            signed_tariff: tariff.id(),
            admission: f.reservation,
            admitted_position: 0,
            signatures: 1,
            bytes: 1,
            retained_bytes: 1,
            replay: 1,
            writes: 1,
            final_check: ServiceEnd::NotProvided(close),
            check_position: 1,
            fee_limit: f.fee.initial,
        };
        let units = [measured.earned(window).unwrap().0];
        let mut entry = metadata::Original {
            join: None,
            measured,
            admission: b"x",
            admission_receipt: None,
            items: &[b"x"],
            manifest: Digest([54; 64]),
            split: &[b"x"],
            confirmation: None,
        };
        let mut accounts = [poster(&f, f.authorization.quote, close, Outcome::Failure, &units).unwrap()];
        let frozen = batch::Frozen {
            payments: vec![accounts[0].distributions(&Issued::new()).unwrap()],
            issued: vec![Issued::new()],
            ordinals: Default::default(),
            worker: f.authorization.payer,
        };
        let capture = |head, accounts: &[Account<'_>], entry: &metadata::Original<'_>| {
            let originals = metadata::Originals { entries: std::slice::from_ref(entry), catalogues: &[], limits: Default::default() };
            record::Closure::capture(f.reservation, head, None, window, accounts, &frozen, &originals)
        };
        let saved = capture(head, &accounts, &entry).unwrap();
        assert!(capture(AssignmentJournalHeadRow { origin: close.origin, ..head }, &accounts, &entry).is_none());
        assert_ne!(capture(AssignmentJournalHeadRow { last_frame: Digest([2; 64]), ..head }, &accounts, &entry).unwrap(), saved);
        // An independently reconstructed finding must match even when it
        // changes no payment, marker or UTXO amount.
        let mut other = close;
        other.digest.0[0] ^= 1;
        entry.measured.final_check = ServiceEnd::NotProvided(other);
        let changed = capture(head, &accounts, &entry).unwrap();
        assert_ne!(changed, saved);
        assert_ne!(borsh::to_vec(&changed).unwrap(), borsh::to_vec(&saved).unwrap());
        entry.measured.final_check = ServiceEnd::Unavailable;
        assert!(capture(head, &accounts, &entry).is_none());
        entry.measured.final_check = ServiceEnd::NotProvided(close);
        entry.measured.check_position += 1;
        assert_ne!(capture(head, &accounts, &entry).unwrap(), saved);
        entry.measured.check_position -= 1;
        entry.manifest.0[0] ^= 1;
        assert_ne!(capture(head, &accounts, &entry).unwrap(), saved);
        entry.manifest.0[0] ^= 1;
        assert_eq!(capture(head, &accounts, &entry).unwrap(), saved);
        accounts[0].reservation.digest.0[0] ^= 1;
        assert_ne!(capture(head, &accounts, &entry).unwrap(), saved);
        assert!(capture(head, &[], &entry).is_none());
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
        initial.check_outputs(&tx, &entries, f.authorization.refund_payload, 10).unwrap();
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
        assert!(payment.check_outputs(&tx, &entries, f.authorization.refund_payload, 10).is_none());
        tx.inputs[0].previous_outpoint = native_assignment_outpoint_v2(coin);
        tx.outputs[1].value = 45;
        tx.finalize();
        entries[0].amount = partial.outputs[1].value;
        payment.check_outputs(&tx, &entries, f.authorization.refund_payload, 10).unwrap();
        let mut last = close;
        last.origin.accepted_tx_ordinal += 1;
        last.origin.carrier_transaction = misaka_palw_positive_contract::rows::NativeHash64(tx.id().as_bytes());
        last.digest = Digest(tx.id().as_bytes());
        let pending = NativeRowBody::AssignmentFunding(f.clone());
        assert_eq!(record::paid_origin(&after, pending.clone(), pending.clone()), Some(None));
        for stale in [f.earned_service_due - 1, f.earned_service_due + 1] {
            let mut wrong = f.clone();
            wrong.earned_service_due = stale;
            assert!(after.settled_body(NativeRowBody::AssignmentFunding(wrong), last).is_none());
        }
        let settled = after.settled_body(pending.clone(), last).unwrap();
        assert_eq!(record::paid_origin(&after, pending.clone(), settled.clone()), Some(Some(last.origin)));
        let NativeRowBody::AssignmentFunding(mut stale) = settled.clone() else { unreachable!() };
        stale.last_settlement = Some(paid);
        assert!(record::paid_origin(&after, pending, NativeRowBody::AssignmentFunding(stale)).is_none());
        assert!(after.settled_body(settled.clone(), last).is_none());
        let NativeRowBody::AssignmentFunding(final_row) = settled else { unreachable!() };
        assert_eq!(final_row.current_outpoint, None);
        assert_eq!(final_row.last_settlement, Some(last));
        assert_eq!(final_row.authorization, f.authorization);
        assert_eq!([final_row.worker, final_row.fee, final_row.capital, final_row.surplus], final_legs);
        assert_eq!((final_row.worker_reserve, final_row.earned_service_due, final_row.liability_floor), (0, 0, 0));
        tx.outputs[1].value = 46;
        assert!(payment.check_outputs(&tx, &entries, f.authorization.refund_payload, 9).is_none());
        f.current_outpoint = None;
        assert!(poster(&f, contract, close, Outcome::Failure, &units).is_none());
    }
}
