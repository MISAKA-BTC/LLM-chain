//! Rebuild the terminal payment sequence from the authenticated closure
//! and the selected, ordered full-spend slots. These are transient views,
//! never a new wire format. Dropping a suffix on detach also drops its
//! ordinal increments; the frozen amounts and earlier debits do not change.
use super::*;
use AssignmentSettlementLegV2 as Leg;
use misaka_palw_positive_contract::rows::AcceptedOrigin;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Ordinals(BTreeMap<(u8, [u8; 64]), u64>);

impl Ordinals {
    pub(super) fn issue(&mut self, leg: Leg, party: PrincipalId) -> Option<u64> {
        let next = self.0.entry((leg as u8, party.0.0)).or_default();
        let n = *next;
        *next = n.checked_add(1)?;
        Some(n)
    }
}

pub(super) struct Frozen {
    pub payments: Vec<Payment>,
    pub issued: Vec<Issued>,
    pub ordinals: Ordinals,
    pub worker: PrincipalId,
}

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub(in crate::palw_state_v2::positive_assignment_funds) struct Line {
    pub obligation: PalwSettlementObligationV1,
    pub service: Option<Unit>,
    pub ordinal: u64,
    pub amount: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub(in crate::palw_state_v2::positive_assignment_funds) struct Full {
    pub assignment: AssignmentId,
    pub purpose: Purpose,
    pub contract: Digest,
    pub reservation: AcceptedMaterial,
    pub liability: AcceptedMaterial,
    pub before: [BalanceLeg; 4],
    pub after: [BalanceLeg; 4],
    pub close: AcceptedMaterial,
    pub original: NativeOutpoint,
    pub input: NativeOutpoint,
    pub origin: AcceptedOrigin,
    pub payment: Payment,
    pub lines: Vec<Line>,
}

type Aux = BTreeMap<(u8, Vec<u8>), Vec<u8>>;

pub(super) fn check_marker(aux: &Aux, line: &Line, input: NativeOutpoint, at: Option<AcceptedOrigin>) -> Option<()> {
    let key = line.obligation.id_v1();
    let bytes = aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, key.to_vec()));
    let Some(event) = at else { return bytes.is_none().then_some(()) };
    let marker = checked_assignment_marker(&key, bytes?, input, event.accepted_daa)?;
    (marker.obligation == line.obligation && marker.amount == line.amount).then_some(())
}

impl Full {
    // The selected parent of this particular transaction must have been
    // free of all its markers. A tip with the right rows does not show
    // that this spend was their first consumer.
    pub(super) fn check_unspent(&self, before: &Aux) -> Option<()> {
        for line in &self.lines {
            check_marker(before, line, self.input, None)?;
        }
        Some(())
    }
}

// A restart or a just-completed batch must authenticate the same history
// without a speculative next debit (including after the very last slot).
pub(super) struct Progress {
    pub completed: Vec<Full>,
    pub pending: usize,
    pub next: Option<Full>,
}

impl Frozen {
    // The UTXO has one combined refund output. Keep the individual
    // original-leg subjects and previous returned quantities underneath it.
    fn lines(&mut self, a: &Account<'_>, index: usize) -> Option<Vec<Line>> {
        // Four source legs, with a successful worker payment replacing
        // the refund on its leg. Each service adds at most one line.
        let count = a.service.len().checked_add(a.legs.len())?;
        let mut lines = Vec::new();
        lines.try_reserve_exact(count).ok()?;
        if lines.capacity() > count {
            return None;
        }
        let debits = a.final_debits()?;
        let left = debits.map(|d| d.refunded);
        if a.burn != [0; 4] {
            return None;
        }
        let payment = self.payments.get(index)?;
        let mut outputs = payment.outputs.iter().copied();
        if debits[0].paid != 0 {
            let Outcome::Success(to) = a.outcome else { return None };
            if outputs.next()? != (to, debits[0].paid) {
                return None;
            }
            lines.push(Line {
                obligation: PalwSettlementObligationV1::assignment_worker_v2(a.assignment, self.worker),
                service: None,
                ordinal: self.ordinals.issue(Leg::WorkerPayment, self.worker)?,
                amount: debits[0].paid,
            });
        }
        let mut unpaid = debits[1].paid;
        for unit in a.service {
            if self.issued.get(index)?.contains(&(unit.purpose, unit.id.0)) {
                continue;
            }
            unpaid = unpaid.checked_sub(unit.amount)?;
            if outputs.next()? != (unit.recipient, unit.amount) {
                return None;
            }
            lines.push(Line {
                obligation: PalwSettlementObligationV1::assignment_service_v2(a.assignment, unit.proof.digest, unit.party),
                service: Some(*unit),
                ordinal: self.ordinals.issue(Leg::ServiceFee, unit.party)?,
                amount: unit.amount,
            });
        }
        if unpaid != 0
            || left.into_iter().try_fold(0u64, u64::checked_add)? != payment.returned
            || payment.burned != 0
            || (payment.returned != 0 && outputs.next()? != (a.refund, payment.returned))
            || outputs.next().is_some()
        {
            return None;
        }
        for (i, amount) in left.into_iter().enumerate().filter(|(_, n)| *n != 0) {
            let leg = if i == 2 { Leg::CapitalReturn } else { Leg::Refund };
            lines.push(Line {
                obligation: PalwSettlementObligationV1::assignment_return_v2(
                    a.assignment,
                    a.original,
                    u8::try_from(i).ok()?,
                    a.owner,
                    a.legs[i].refunded,
                ),
                service: None,
                ordinal: self.ordinals.issue(leg, a.owner)?,
                amount,
            });
        }
        (!lines.is_empty()).then_some(lines)
    }

    pub(super) fn reopen(
        mut self,
        accounts: &[Account<'_>],
        completed: &[(NativeOutpoint, AcceptedOrigin)],
        candidate: Option<(usize, AcceptedOrigin)>,
        aux: &Aux,
    ) -> Option<Progress> {
        let pending = accounts.len().checked_sub(completed.len())?;
        if usize::from(candidate.is_some()) > pending || accounts.len() != self.payments.len() || self.issued.len() != accounts.len() {
            return None;
        }
        let key = |p: NativeOutpoint| (p.transaction.0, p.index);
        let mut available = BTreeMap::new();
        let mut carriers = BTreeSet::new();
        let mut consumed = BTreeSet::new();
        for (i, a) in accounts.iter().enumerate() {
            if available.insert(key(a.original), i).is_some() {
                return None;
            }
            carriers.insert(a.current.transaction.0);
        }
        let mut previous = accounts.first()?.close.origin;
        let mut result = None;
        let mut restored = Vec::new();
        restored.try_reserve_exact(completed.len()).ok()?;
        for old in completed.iter().map(Some).chain(candidate.map(|_| None)) {
            let (at, original) = match old {
                Some((original, origin)) => (*origin, *original),
                None => {
                    let (i, at) = candidate?;
                    (at, accounts.get(i)?.original)
                }
            };
            let i = available.remove(&key(original))?;
            let a = accounts.get(i)?;
            if !precedes(previous, at) || !carriers.insert(at.carrier_transaction.0) {
                return None;
            }
            let lines = self.lines(a, i)?;
            for line in &lines {
                if !consumed.insert(line.obligation.id_v1()) {
                    return None;
                }
                check_marker(aux, line, a.current, old.map(|r| r.1))?;
            }
            let expected = Full {
                assignment: a.assignment,
                purpose: a.purpose,
                contract: a.contract,
                reservation: a.reservation,
                liability: a.liability,
                before: a.legs,
                after: a.final_legs()?,
                close: a.close,
                original,
                input: a.current,
                origin: at,
                payment: self.payments.get(i)?.clone(),
                lines,
            };
            if old.is_some() {
                restored.push(expected);
            } else {
                result = Some(expected);
            }
            previous = at;
        }
        // An omitted prior slot must not reset another account's ordinal.
        // Probe only its once subjects. These speculative counters are local.
        for (_, i) in available {
            let a = accounts.get(i)?;
            for line in self.lines(a, i)? {
                if !consumed.insert(line.obligation.id_v1()) {
                    return None;
                }
                check_marker(aux, &line, a.current, None)?;
            }
        }
        Some(Progress { completed: restored, pending, next: result })
    }

    #[cfg(test)]
    pub(super) fn replay(
        self,
        accounts: &[Account<'_>],
        completed: &[Full],
        candidate: Option<(usize, AcceptedOrigin)>,
        aux: &Aux,
    ) -> Option<Progress> {
        let origins: Vec<_> = completed.iter().map(|r| (r.original, r.origin)).collect();
        let result = self.reopen(accounts, &origins, candidate, aux)?;
        (result.completed.as_slice() == completed).then_some(result)
    }

    #[cfg(test)]
    fn next(self, accounts: &[Account<'_>], completed: &[Full], index: usize, origin: AcceptedOrigin, aux: &Aux) -> Option<Full> {
        self.replay(accounts, completed, Some((index, origin)), aux)?.next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use crate::palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_ROW_VERSION_V1;
    use misaka_palw_positive_contract::identity::PUBKEY_BYTES;
    use misaka_palw_positive_contract::rows::NativeHash64;

    fn install(aux: &mut Aux, full: &Full) {
        for line in &full.lines {
            let marker = PalwSettlementOnceRowV1 {
                version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
                obligation: line.obligation,
                consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
                amount: line.amount,
                debit: PalwSettlementDebitV1::NativeUtxo { outpoint: native_assignment_outpoint_v2(full.input), amount: line.amount },
                settled_daa: full.origin.accepted_daa,
            };
            let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, marker.obligation.id_v1().to_vec());
            assert!(aux.insert(key, borsh::to_vec(&marker).unwrap()).is_none());
        }
    }

    #[test]
    fn independent_full_slots_share_ordinals_but_keep_original_amounts_on_detach() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let payer = row.authorization.payer;
        let leg = |n| BalanceLeg { initial: n, remaining: n, paid: 0, burned: 0, refunded: 0 };
        let point = |i| NativeOutpoint { index: i, ..row.original_outpoint };
        let at = |n: u8| AcceptedOrigin {
            accepting_block: NativeHash64([91; 64]),
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: u32::from(n),
            accepted_blue_score: 32,
            accepted_daa: 30,
            ..row.reservation.origin
        };
        let close = AcceptedMaterial { origin: at(20), digest: Digest([77; 64]) };
        let unit = |n: u8| Unit {
            account: point(u32::from(n)),
            purpose: n,
            id: Digest([n + 1; 64]),
            party: payer,
            recipient: Digest([5; 64]),
            amount: u64::from(n) + 1,
            proof: AcceptedMaterial { origin: at(11 + n), digest: Digest([n + 1; 64]) },
            position: u64::from(n),
        };
        let units = [unit(0), unit(1), unit(2)];
        let account = |i: usize, purpose| Account {
            assignment: row.assignment,
            purpose,
            original: units[i].account,
            current: units[i].account,
            contract: Digest([45; 64]),
            reservation: row.reservation,
            liability: row.liability,
            owner: payer,
            refund: row.authorization.refund_payload,
            initial: 15,
            legs: [leg(0), leg(5), leg(10), leg(0)],
            service: std::slice::from_ref(&units[i]),
            burn: [0; 4],
            outcome: Outcome::Failure,
            close,
        };
        let accounts = [account(0, Purpose::PosterA), account(1, Purpose::CaseC), account(2, Purpose::ProverJoin)];
        let frozen = || {
            let issued = vec![Issued::new(); 3];
            let window = Window::new(30, 40, 10, 5, 40, 30, 29).unwrap();
            let payments = close_accounts(&accounts, &issued, window, Some(point(1)), &[point(2)]).unwrap();
            let mut ordinals = Ordinals::default();
            // Two partial payments under the same provider preceded closure.
            assert_eq!(ordinals.issue(Leg::ServiceFee, payer), Some(0));
            assert_eq!(ordinals.issue(Leg::ServiceFee, payer), Some(1));
            Frozen { issued, payments, ordinals, worker: payer }
        };
        // Equal totals cannot authorize a different recipient, ordering
        // or distribution between service and refund.
        let mut wrong = frozen();
        wrong.payments[0].outputs[0].0.0[0] ^= 1;
        assert!(wrong.lines(&accounts[0], 0).is_none());
        let mut wrong = frozen();
        wrong.payments[0].outputs.swap(0, 1);
        assert!(wrong.lines(&accounts[0], 0).is_none());
        let mut wrong = frozen();
        wrong.payments[0].outputs[0].1 += 1;
        wrong.payments[0].outputs[1].1 -= 1;
        assert!(wrong.lines(&accounts[0], 0).is_none());
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let mut aux = Aux::new();
            let mut history = Vec::new();
            for (k, i) in order.into_iter().enumerate() {
                let event = at(21 + k as u8);
                let paid = frozen().next(&accounts, &history, i, event, &aux).unwrap();
                assert_eq!(paid.payment.returned, 14 - i as u64);
                assert_eq!(paid.before, accounts[i].legs);
                assert_eq!(paid.after[1].paid, units[i].amount);
                assert!(paid.after.iter().all(|leg| leg.remaining == 0));
                assert_eq!(paid.lines[0].service, Some(units[i]));
                assert_eq!(paid.lines.iter().map(|l| l.ordinal).collect::<Vec<_>>(), [k as u64 + 2, k as u64, k as u64]);
                if k > 0 {
                    assert!(frozen().next(&accounts, &history, i, history[0].origin, &aux).is_none());
                    let mut changed = history.clone();
                    changed[0].reservation.digest.0[0] ^= 1;
                    assert!(frozen().next(&accounts, &changed, i, event, &aux).is_none());
                    let mut changed = history.clone();
                    changed[0].after[1].paid += 1;
                    assert!(frozen().next(&accounts, &changed, i, event, &aux).is_none());
                    let mut changed = history.clone();
                    changed[0].lines[0].service.as_mut().unwrap().position += 1;
                    assert!(frozen().next(&accounts, &changed, i, event, &aux).is_none());
                    let mut stale = history.clone();
                    stale[0].lines[0].ordinal += 1;
                    assert!(frozen().next(&accounts, &stale, i, event, &aux).is_none());
                    assert!(frozen().next(&accounts, &[], i, event, &aux).is_none());
                    assert!(frozen().next(&accounts, &history, order[0], event, &aux).is_none());
                }
                paid.check_unspent(&aux).unwrap();
                install(&mut aux, &paid);
                assert!(paid.check_unspent(&aux).is_none());
                history.push(paid);
            }
            let mut origins: Vec<_> = history.iter().map(|full| (full.original, full.origin)).collect();
            let complete = frozen().reopen(&accounts, &origins, None, &aux).unwrap();
            assert_eq!(complete.completed, history);
            origins.swap(0, 1);
            assert!(frozen().reopen(&accounts, &origins, None, &aux).is_none());
            origins.swap(0, 1);
            origins[1].1.carrier_transaction = origins[0].1.carrier_transaction;
            assert!(frozen().reopen(&accounts, &origins, None, &aux).is_none());
            assert_eq!(complete.pending, 0);
            assert!(complete.next.is_none());
            assert!(frozen().next(&accounts, &history, order[0], at(27), &aux).is_none());
            assert!(frozen().replay(&accounts, &history[..2], None, &aux).is_none());
            let mut changed = history.clone();
            changed[2].lines[0].amount += 1;
            assert!(frozen().replay(&accounts, &changed, None, &aux).is_none());
            let mut missing = aux.clone();
            let last = history[2].lines.last().unwrap();
            missing.remove(&(PALW_SETTLEMENT_ONCE_TABLE_V1, last.obligation.id_v1().to_vec()));
            assert!(frozen().replay(&accounts, &history, None, &missing).is_none());
            // Recover every selected prefix in both directions. The
            // untouched funding slots remain reserved for the same owners.
            for paid in [3, 2, 1, 0, 1, 2, 3] {
                let mut prefix = Aux::new();
                for item in &history[..paid] {
                    install(&mut prefix, item);
                }
                let restored = frozen().replay(&accounts, &history[..paid], None, &prefix).unwrap();
                assert_eq!(restored.pending, history.len() - paid);
                if let Some(next) = history.get(paid) {
                    let slot = frozen().next(&accounts, &history[..paid], order[paid], next.origin, &prefix).unwrap();
                    assert_eq!(&slot, next);
                }
            }
            let mut parent = Aux::new();
            install(&mut parent, &history[0]);
            assert_eq!(frozen().replay(&accounts, &history[..1], None, &parent).unwrap().pending, 2);
            assert!(frozen().next(&accounts, &history[..2], order[2], at(25), &parent).is_none());
            let alternate = frozen().next(&accounts, &history[..1], order[2], at(26), &parent).unwrap();
            assert_eq!(alternate.lines[0].ordinal, 3);
            assert_eq!(alternate.payment, history[2].payment);
            assert_eq!(alternate.lines[0].obligation, history[2].lines[0].obligation);
        }
    }
}
