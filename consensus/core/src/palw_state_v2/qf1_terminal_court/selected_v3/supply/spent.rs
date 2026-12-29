//! G14 native fee debits and still-assigned inputs. A released but unused assignment is
//! not a debit, and an unrelated quote is not an entitlement to a coin.
use super::*;
use court::accepted::{Carrier, source};

// Compact temporary projection for the snapshot pass. The canonical
// route order visits all Claims before the first docket. No second scan
// of each journal is needed for cross-claim checks.
const _: () = assert!(CLAIM < DOCKET);

#[derive(Default)]
pub(in super::super) struct Spent {
    inputs: Vec<Hash64>,
    ids: Vec<Hash64>,
    sealed: bool,
}

impl Spent {
    pub(in super::super) fn append(&mut self, account: &court::MaterialAccount) -> io::Result<()> {
        if self.sealed {
            return Err(invalid());
        }
        let held = account.responses.filter(|r| r.held);
        self.inputs.try_reserve(account.charges.len().checked_add(2).ok_or_else(invalid)?).map_err(|_| io::ErrorKind::OutOfMemory)?;
        self.ids.try_reserve(account.charges.len()).map_err(|_| io::ErrorKind::OutOfMemory)?;
        if let Some(owner) = held {
            for point in owner.current {
                self.inputs.push(source(point)?);
            }
        }
        for (&tx, payment) in &account.charges {
            self.ids.push(tx);
            // A voluntary single-leg spend can leave both native assignment
            // keys intact. Count that coin once within its own claim only.
            if held.is_none_or(|owner| !owner.current.contains(&payment.input)) {
                self.inputs.push(source(payment.input)?);
            }
        }
        Ok(())
    }

    // Only the new payment and new assignment belong to this edge.
    // One request may cover multiple coordinates, already coalesced
    // by the account. Never reconstruct a debit from a quiet lock.
    pub(in super::super) fn edge(
        &mut self,
        account: &court::MaterialAccount,
        now: Observed,
        original: Observed,
    ) -> io::Result<()> {
        if self.sealed {
            return Err(invalid());
        }
        let assigned = if original.block == now.block {
            let pair = account.responses.ok_or_else(invalid)?.original;
            self.inputs.try_reserve(2).map_err(|_| io::ErrorKind::OutOfMemory)?;
            for point in pair {
                self.inputs.push(source(point)?);
            }
            Some(pair)
        } else {
            None
        };
        for (&id, payment) in &account.charges {
            if payment.block == now.block {
                // Within one account the charge may itself use a held
                // leg. Account::record already enforces one debit per leg.
                if assigned.is_none_or(|pair| !pair.contains(&payment.input)) {
                    self.inputs.try_reserve(1).map_err(|_| io::ErrorKind::OutOfMemory)?;
                    self.inputs.push(source(payment.input)?);
                }
                self.ids.try_reserve(1).map_err(|_| io::ErrorKind::OutOfMemory)?;
                self.ids.push(id);
            }
        }
        Ok(())
    }

    pub(in super::super) fn check_dockets(&mut self, route: &Route) -> io::Result<()> {
        self.seal()?;
        if !self.inputs.is_empty() {
            docket::check_consumed(route, self)?;
        }
        Ok(())
    }

    pub(in super::super) fn seal(&mut self) -> io::Result<()> {
        if !self.sealed {
            for index in [&mut self.inputs, &mut self.ids] {
                index.sort_unstable();
                if index.windows(2).any(|pair| pair[0] == pair[1]) {
                    return Err(invalid());
                }
            }
            self.sealed = true;
        }
        Ok(())
    }

    fn separate(&self, tx: Hash64, ordinary: Hash64, locked: Option<Hash64>) -> io::Result<()> {
        if !self.sealed
            || self.ids.binary_search(&tx).is_ok()
            || [Some(ordinary), locked].into_iter().flatten().any(|id| self.inputs.binary_search(&id).is_ok())
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(in super::super) fn check(&mut self, records: &[Carrier]) -> io::Result<()> {
        self.seal()?;
        for event in records {
            self.separate(event.tx, event.ordinary, event.locked.map(|(id, _)| id))?;
            if event.retired_deposit_source()?.is_some_and(|id| self.inputs.binary_search(&id).is_ok()) {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

// A client's prospective UTXO still needs the historical spent check
// after a provider role, reservation or actual response pair has moved.
pub(in super::super) fn check_proposed(
    route: &Route,
    ordinary: TransactionOutpoint,
    deposit: Option<TransactionOutpoint>,
) -> io::Result<()> {
    let prefix = [court::TAG.as_slice(), &[KIND]].concat();
    for ((_, k), raw) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        if !is_row(k) {
            return Err(invalid());
        }
        let duty: Duty = borsh::from_slice(raw)?;
        for (main, reference) in std::iter::once(duty.paid).chain(duty.reply.map(|(_, fees)| fees)) {
            if std::iter::once(main).chain(reference).any(|(_, point, _, _)| point == ordinary || Some(point) == deposit) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn input(n: u64) -> TransactionOutpoint {
        TransactionOutpoint::new(h(n), 0)
    }
    fn at(n: u64) -> Observed {
        Observed { block: h(n), daa: 42, ms: n }
    }
    fn fee(n: u64) -> Debit {
        (h(n), input(n + 100), h(n + 200), 3)
    }

    #[test]
    fn auxiliary_response_debit_cannot_reappear_as_a_different_claims_fee_or_deposit() {
        let mut first = Account::default();
        first.record_fees(at(7), (fee(1), Some(fee(2))), true).unwrap();
        let mut second = Account::default();
        second.record_fees(at(8), (fee(3), None), false).unwrap();
        let mut paid = Spent::default();
        paid.append(&first.receipts).unwrap();
        paid.append(&second.receipts).unwrap();
        paid.seal().unwrap();
        let reference = source(fee(2).1).unwrap();
        let fresh = source(input(700)).unwrap();
        let nonspent = source(input(701)).unwrap();
        paid.separate(h(90), fresh, Some(nonspent)).unwrap();
        assert!(paid.separate(h(90), reference, None).is_err());
        assert!(paid.separate(h(90), fresh, Some(reference)).is_err());
        assert!(paid.separate(fee(3).0, fresh, None).is_err());
        assert!(paid.append(&second.receipts).is_err());

        for duplicate in [(h(81), fee(2).1, h(11), 1), (fee(2).0, input(82), h(11), 1)] {
            let mut other = Account::default();
            other.record_fees(at(10), (duplicate, None), false).unwrap();
            let mut restore = Spent::default();
            restore.append(&other.receipts).unwrap();
            restore.append(&first.receipts).unwrap();
            assert!(restore.seal().is_err());
        }
    }

    #[test]
    fn releasing_the_pair_only_frees_the_still_unspent_leg() {
        let mut a = Account::default();
        a.record_fees(at(7), (fee(1), None), true).unwrap();
        let current = [fee(1).1, input(71)];
        for held in [true, false] {
            a.receipts.responses = Some(court::ResponseFunding {
                original: current,
                current,
                payer: fee(1).2,
                maximum: 80,
                remaining: 77,
                supplier_paid: 3,
                third_party_paid: 0,
                held,
            });
            let mut paid = Spent::default();
            paid.append(&a.receipts).unwrap();
            paid.seal().unwrap();
            assert!(paid.separate(h(90), source(current[0]).unwrap(), None).is_err());
            assert_eq!(paid.separate(h(90), source(current[1]).unwrap(), None).is_err(), held);
        }
    }

    #[test]
    fn filing_preflight_reopens_actual_fees_after_release_until_their_detach() {
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 50,
            request: at(6),
            paid: (fee(10), None),
            reply: Some((at(7), (fee(11), Some(fee(12))))),
            inconclusive: None,
        };
        let k = (TABLE, index(h(20), h(21)));
        route.aux.insert(k.clone(), borsh::to_vec(&duty).unwrap());
        for n in 10..=12 {
            assert!(check_proposed(&route, fee(n).1, None).is_err());
            assert!(check_proposed(&route, input(300), Some(fee(n).1)).is_err());
        }
        check_proposed(&route, input(300), Some(input(301))).unwrap();
        route.aux.insert(k.clone(), borsh::to_vec(&Duty { reply: None, ..duty }).unwrap());
        check_proposed(&route, fee(11).1, Some(fee(12).1)).unwrap();
        assert!(check_proposed(&route, fee(10).1, None).is_err());
        route.aux.remove(&k);
        check_proposed(&route, fee(10).1, None).unwrap();
    }
}
