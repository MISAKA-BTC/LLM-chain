//! Generation change of a selected-edge book. All decisions belong to the
//! same checked selected parent. No release is inferred from a clock, a new
//! ROLE assignment, absence of a row in a pruned view, or the local book.
//!
//! The caller must bind the old book to the predecessor's native row, check
//! the successor contract and its generation, and install under the same
//! branch/import guard as the independently replayed projection. The durable
//! booking history and input receipts must participate in undo/redo and IBD.
//! Never install a compacted prior directly or use it as signing authority.

use super::{Batch, Book, Coin, Id, Slot};
use std::{collections::BTreeMap, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Handover {
    pub genesis: Id,
    pub predecessor: Id,
    pub assignment: Id,
    pub generation: u64,
    pub previous_edge: u64,
    pub base_edge: u64,
    pub state_root: Id,
    pub accepting_child: Id,
    pub import_epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    /// Includes missing terminal, authority, history or retention records.
    Unknown,
    /// Complete selected booking history excludes this owner. Absence from a
    /// bounded cache or from the current book does not establish freshness.
    Fresh,
    /// The original outstanding duties, including all retained stock, are
    /// fully covered by this exact batch for the projection being checked.
    Live,
    /// The original authority has settled all duties. The selected receipt
    /// binds this owner and the original batch, permanently consumes its ID
    /// on this branch and proves the original retention bound. A tombstone
    /// query additionally requires all original input dispositions settled.
    Closed {
        owner: Id,
        receipt: Id,
        terminal_edge: u64,
        evidence_end_exclusive: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Input {
    /// Missing proof or outstanding delegation, lock or spend.
    Unknown,
    /// A free selected UTXO with no outstanding assignment or encumbrance.
    Spendable,
    /// Selected spend by the original assignment, never spendable again.
    Spent { owner: Id, receipt: Id },
    /// Confirmed return of an unused input to the spendable selected set.
    Returned { owner: Id, receipt: Id },
}

/// Native, read-only adapter. Read all three answers from a single guarded
/// view, including the complete historical booking index. Return Unknown
/// for unavailable facts and an error for inconsistent data. No defaults.
/// The receipt in each input result identifies the owner's closure record.
pub(crate) trait SelectedLedger {
    fn handover(&self) -> io::Result<Handover>;
    /// Empty slices identify an existing tombstone. Otherwise the parameters
    /// are the exact original batch or the proposed new booking.
    fn owner(&self, owner: Id, slots: &[Slot], coins: &[(Id, u32)]) -> io::Result<Owner>;
    fn input(&self, coin: (Id, u32)) -> io::Result<Input>;
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent TB1 reservation rollover")
}

fn pending() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "unconfirmed selected TB1 reservation or stock")
}

fn check_view(at: Handover, ledger: &impl SelectedLedger) -> io::Result<()> {
    if [at.genesis, at.predecessor, at.assignment, at.state_root, at.accepting_child].contains(&[0; 64])
        || at.assignment == at.predecessor
        || at.previous_edge >= at.base_edge
        || at != ledger.handover()?
    {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) struct Rollover<'a> {
    original: &'a Book,
    at: Handover,
    prior: Book,
    // Bound by MAX_COINS. An old input may be reassigned in the same
    // transition only against the exact disposition used for removal.
    returned: BTreeMap<Coin, (Id, Id)>,
    // When an old stock interval expires without a verified disposition,
    // the next stock bound is unknown. Do not guess its size, duplicate a
    // duty, extend a marker or let new work borrow that space.
    uncertain_stock_from: Option<u64>,
}

impl Book {
    pub(crate) fn rollover(&self, at: Handover, ledger: &impl SelectedLedger) -> io::Result<Rollover<'_>> {
        check_view(at, ledger)?;
        if !self.exclusive_marker_limit() || !self.contains(at.predecessor) || self.owners.contains_key(&at.assignment) {
            return Err(invalid());
        }
        let next = at.base_edge.checked_add(1).ok_or_else(invalid)?;
        let mut prior = self.clone();
        let mut returned = BTreeMap::new();
        let mut uncertain_stock_from: Option<u64> = None;
        for (&id, entry) in &self.owners {
            let (slots, coins) = match entry {
                Some(batch) => (batch.slots.as_slice(), batch.coins.as_slice()),
                None => (&[][..], &[][..]),
            };
            match ledger.owner(id, slots, coins)? {
                Owner::Fresh => return Err(invalid()),
                Owner::Live if entry.is_none() => return Err(invalid()),
                Owner::Live => continue,
                Owner::Unknown => {}
                Owner::Closed {
                    owner,
                    receipt,
                    terminal_edge,
                    evidence_end_exclusive,
                } => {
                    if owner != id || receipt == [0; 64] || terminal_edge > at.base_edge {
                        return Err(invalid());
                    }
                    if evidence_end_exclusive <= next && slots.iter().all(|s| s.end <= next) {
                        let mut settled = true;
                        for &coin in coins {
                            match ledger.input(coin)? {
                                Input::Spent { owner, receipt: proof } if owner == id && proof == receipt => {}
                                Input::Returned { owner, receipt: proof } if owner == id && proof == receipt => {
                                    returned.insert(coin, (owner, proof));
                                }
                                Input::Unknown | Input::Spendable => settled = false,
                                _ => return Err(invalid()),
                            }
                        }
                        if settled {
                            if entry.is_some() {
                                prior.release(id).map_err(|_| invalid())?;
                            }
                            prior.owners.remove(&id);
                        } else {
                            for coin in coins {
                                returned.remove(coin);
                            }
                        }
                        continue;
                    }
                    if entry.is_none() {
                        return Err(invalid());
                    }
                }
            }
            for s in slots.iter().filter(|s| s.load[8] != 0) {
                uncertain_stock_from = Some(uncertain_stock_from.unwrap_or(s.end).min(s.end));
            }
        }
        check_view(at, ledger)?;
        Ok(Rollover {
            original: self,
            at,
            prior,
            returned,
            uncertain_stock_from,
        })
    }
}

impl Rollover<'_> {
    /// For independent projection only. Use verify before staging the result.
    pub(crate) fn prior(&self) -> &Book {
        &self.prior
    }

    fn add(&self, trial: &mut Book, id: Id, batch: &Batch, ledger: &impl SelectedLedger) -> io::Result<()> {
        if id == [0; 64]
            || self.original.owners.contains_key(&id)
            || batch.coins.is_empty()
            || batch.slots.iter().any(|s| s.start <= self.at.base_edge)
        {
            return Err(invalid());
        }
        if self
            .uncertain_stock_from
            .is_some_and(|edge| batch.slots.iter().any(|s| s.load[8] != 0 && s.end > edge))
            || ledger.owner(id, &batch.slots, &batch.coins)? != Owner::Fresh
        {
            return Err(pending());
        }
        for &coin in &batch.coins {
            if coin.0 == [0; 64] {
                return Err(invalid());
            }
            if self.original.coins.contains(&coin) {
                if !self.returned.contains_key(&coin) {
                    return Err(pending());
                }
                continue;
            }
            match ledger.input(coin)? {
                Input::Spendable => {}
                Input::Returned { owner, receipt } if owner != [0; 64] && owner != id && receipt != [0; 64] => {}
                _ => return Err(pending()),
            }
        }
        trial.reserve(id, &batch.slots, &batch.coins).map_err(|_| invalid())
    }

    /// Recheck the complete release decisions and require the exact protected
    /// prior plus a fresh ROLE and at most one atomic paid batch. The caller
    /// validates service terms and signatures in the native projection path.
    /// Failure leaves both books intact. A rejected paid attempt can be
    /// independently projected again with ROLE alone.
    pub(crate) fn verify(&self, prior: &Book, projected: &Book, ledger: &impl SelectedLedger) -> io::Result<()> {
        let replay = self.original.rollover(self.at, ledger)?;
        if prior != &self.prior
            || prior != replay.prior()
            || self.returned != replay.returned
            || self.uncertain_stock_from != replay.uncertain_stock_from
        {
            return Err(invalid());
        }
        let role = self.at.assignment;
        let mut trial = prior.clone();
        let role_batch = projected.owners.get(&role).and_then(Option::as_ref).ok_or_else(invalid)?;
        self.add(&mut trial, role, role_batch, ledger)?;
        let mut paid = false;
        for (&id, entry) in &projected.owners {
            if id == role || prior.owners.contains_key(&id) {
                continue;
            }
            if paid {
                return Err(invalid());
            }
            self.add(&mut trial, id, entry.as_ref().ok_or_else(invalid)?, ledger)?;
            paid = true;
        }
        if &trial != projected {
            return Err(invalid());
        }
        check_view(self.at, ledger)
    }
}

#[cfg(test)]
mod tests {
    use super::super::MAX_OWNERS;
    use super::*;

    fn key(n: u64) -> Id {
        let mut id = [0; 64];
        id[..8].copy_from_slice(&n.to_le_bytes());
        id
    }

    fn coin(n: u64) -> (Id, u32) {
        (key(n), 0)
    }

    fn slot(start: u64, end: u64, axis: usize) -> Slot {
        let mut load = [0; 9];
        load[axis] = 1;
        Slot { start, end, load }
    }

    fn at(n: u64) -> Handover {
        Handover {
            genesis: [1; 64],
            predecessor: key(n - 1),
            assignment: key(n),
            generation: n,
            previous_edge: n - 1,
            base_edge: n,
            state_root: [3; 64],
            accepting_child: [4; 64],
            import_epoch: 7,
        }
    }

    fn closed(n: u64, edge: u64, end: u64) -> Owner {
        Owner::Closed {
            owner: key(n),
            receipt: [9; 64],
            terminal_edge: edge,
            evidence_end_exclusive: end,
        }
    }

    struct View {
        at: Handover,
        owners: BTreeMap<Id, Owner>,
        inputs: BTreeMap<(Id, u32), Input>,
    }

    impl View {
        fn new(n: u64) -> Self {
            Self {
                at: at(n),
                owners: BTreeMap::from([(key(n), Owner::Fresh)]),
                inputs: BTreeMap::from([(coin(n), Input::Spendable)]),
            }
        }
    }

    impl SelectedLedger for View {
        fn handover(&self) -> io::Result<Handover> {
            Ok(self.at)
        }

        fn owner(&self, owner: Id, _: &[Slot], _: &[(Id, u32)]) -> io::Result<Owner> {
            Ok(self.owners.get(&owner).copied().unwrap_or(Owner::Unknown))
        }

        fn input(&self, coin: (Id, u32)) -> io::Result<Input> {
            Ok(self.inputs.get(&coin).copied().unwrap_or(Input::Unknown))
        }
    }

    fn initial() -> Book {
        let mut book = Book::new([1; 9]).unwrap();
        book.reserve(key(1), &[slot(2, 3, 0)], &[coin(1)]).unwrap();
        book
    }

    fn propose(prior: &Book, n: u64) -> Book {
        let mut book = prior.clone();
        book.reserve(key(n), &[slot(n + 1, n + 2, 0)], &[coin(n)]).unwrap();
        book
    }

    #[test]
    fn history_outlives_the_bounded_book_and_rejects_old_paid_ids() {
        let mut book = initial();
        // Model a selected history in which the only first booking is
        // generation n. Prior receipts remain authoritative after compaction.
        let mut ledger = View::new(2);
        for n in 2..=(MAX_OWNERS as u64 + 3) {
            ledger.at = at(n);
            ledger.owners.insert(key(n), Owner::Fresh);
            ledger.inputs.insert(coin(n), Input::Spendable);
            ledger.owners.insert(key(n - 1), closed(n - 1, n, n + 1));
            ledger.inputs.insert(
                coin(n - 1),
                Input::Spent {
                    owner: key(n - 1),
                    receipt: [9; 64],
                },
            );
            let change = book.rollover(at(n), &ledger).unwrap();
            let projected = propose(change.prior(), n);
            change.verify(change.prior(), &projected, &ledger).unwrap();
            assert_eq!(projected.owners.len(), 1);
            if n > MAX_OWNERS as u64 {
                let mut replay = projected.clone();
                ledger.inputs.insert(coin(n + 1), Input::Spendable);
                replay.reserve(key(1), &[slot(n + 2, n + 3, 1)], &[coin(n + 1)]).unwrap();
                assert!(change.verify(change.prior(), &replay, &ledger).is_err());
            }
            book = projected;
        }
    }

    #[test]
    fn unknown_court_and_paid_keep_exact_terms_and_exclusive_inputs() {
        let mut book = initial();
        book.reserve(key(5), &[slot(4, 8, 0)], &[coin(5)]).unwrap();
        book.reserve(key(6), &[slot(2, 7, 8)], &[coin(6)]).unwrap();
        let mut ledger = View::new(2);
        ledger.owners.insert(key(5), Owner::Live);
        let change = book.rollover(at(2), &ledger).unwrap();
        assert_eq!(change.prior(), &book);
        let projected = propose(change.prior(), 2);
        change.verify(&book, &projected, &ledger).unwrap();
        let mut altered = projected.clone();
        altered.release(key(5)).unwrap();
        assert!(change.verify(&book, &altered, &ledger).is_err());
        assert!(change.verify(&altered, &projected, &ledger).is_err());
        let mut paid = projected.clone();
        assert!(paid.reserve(key(8), &[slot(4, 5, 0)], &[coin(8)]).is_err());
        assert!(paid.reserve(key(8), &[slot(8, 9, 1)], &[coin(6)]).is_err());
        assert_eq!(paid, projected);
        ledger.inputs.insert(coin(8), Input::Spendable);
        ledger.owners.insert(key(8), Owner::Fresh);
        paid.reserve(key(8), &[slot(7, 9, 8)], &[coin(8)]).unwrap();
        assert!(change.verify(&book, &paid, &ledger).is_err());
        assert_eq!(book, *change.prior());
    }

    #[test]
    fn neither_elapsed_time_nor_free_utxo_releases_an_unresolved_batch() {
        let mut book = initial();
        book.reserve(key(5), &[slot(2, 3, 8)], &[coin(5), coin(6)]).unwrap();
        let mut ledger = View::new(2);
        let returned = Input::Returned {
            owner: key(5),
            receipt: [9; 64],
        };
        ledger.inputs.insert(coin(5), returned);
        ledger.inputs.insert(coin(6), Input::Spendable);
        ledger.owners.insert(key(5), closed(5, 2, 3));
        assert_eq!(book.rollover(at(2), &ledger).unwrap().prior(), &book);
        ledger.inputs.insert(
            coin(6),
            Input::Spent {
                owner: key(5),
                receipt: [9; 64],
            },
        );
        ledger.owners.insert(key(5), closed(5, 2, 4));
        assert_eq!(book.rollover(at(2), &ledger).unwrap().prior(), &book);
        ledger.owners.insert(key(5), closed(5, 2, 3));
        let change = book.rollover(at(2), &ledger).unwrap();
        assert_eq!(change.prior(), &initial());
        let mut role = change.prior().clone();
        role.reserve(key(2), &[slot(3, 4, 0)], &[coin(5)]).unwrap();
        change.verify(change.prior(), &role, &ledger).unwrap();
        let mut spent = change.prior().clone();
        spent.reserve(key(2), &[slot(3, 4, 0)], &[coin(6)]).unwrap();
        assert!(change.verify(change.prior(), &spent, &ledger).is_err());
        // Same compacted book, different disposition. The projected
        // handover must still be discarded and independently rebuilt.
        ledger.inputs.insert(coin(6), returned);
        assert!(change.verify(change.prior(), &role, &ledger).is_err());
        ledger.inputs.insert(coin(6), Input::Unknown);
        assert!(change.verify(change.prior(), &role, &ledger).is_err());
        ledger.inputs.insert(
            coin(6),
            Input::Spent {
                owner: key(1),
                receipt: [9; 64],
            },
        );
        assert!(book.rollover(at(2), &ledger).is_err());
        ledger.inputs.insert(
            coin(6),
            Input::Spent {
                owner: key(5),
                receipt: [8; 64],
            },
        );
        assert!(book.rollover(at(2), &ledger).is_err());
        assert!(book.contains(key(5)));
    }

    #[test]
    fn tombstones_need_durable_authority_and_live_deadlines_survive() {
        let mut book = initial();
        book.reserve(key(5), &[slot(1, 2, 1)], &[coin(5)]).unwrap();
        book.release(key(5)).unwrap();
        book.reserve(key(6), &[slot(4, 5, 2)], &[coin(6)]).unwrap();
        let mut ledger = View::new(2);
        ledger.owners.insert(key(6), closed(6, 2, 3));
        ledger.inputs.insert(
            coin(6),
            Input::Returned {
                owner: key(6),
                receipt: [9; 64],
            },
        );
        assert_eq!(book.rollover(at(2), &ledger).unwrap().prior(), &book);
        ledger.owners.insert(key(5), closed(6, 2, 3));
        assert!(book.rollover(at(2), &ledger).is_err());
        ledger.owners.insert(key(5), closed(5, 3, 3));
        assert!(book.rollover(at(2), &ledger).is_err());
        ledger.owners.insert(key(5), closed(5, 2, 3));
        let change = book.rollover(at(2), &ledger).unwrap();
        assert!(!change.prior().owners.contains_key(&key(5)));
        assert!(change.prior().contains(key(6)));
        let mut projected = propose(change.prior(), 2);
        projected.reserve(key(5), &[slot(5, 6, 1)], &[coin(5)]).unwrap();
        ledger.inputs.insert(coin(5), Input::Spendable);
        ledger.owners.insert(key(5), Owner::Fresh);
        assert!(change.verify(change.prior(), &projected, &ledger).is_err());
    }

    #[test]
    fn stale_view_and_unproven_additions_never_install() {
        let book = initial();
        let mut ledger = View::new(2);
        let change = book.rollover(at(2), &ledger).unwrap();
        let role = propose(&book, 2);
        assert!(change.verify(&book, &book, &ledger).is_err());
        ledger.at.import_epoch += 1;
        assert!(change.verify(&book, &role, &ledger).is_err());
        ledger.at = at(2);
        ledger.inputs.clear();
        assert!(change.verify(&book, &role, &ledger).is_err());
        ledger.inputs.insert(coin(2), Input::Spendable);
        let mut paid = role;
        paid.reserve(key(5), &[slot(3, 4, 1)], &[coin(5)]).unwrap();
        ledger.inputs.insert(coin(5), Input::Spendable);
        assert!(change.verify(&book, &paid, &ledger).is_err());
        ledger.owners.insert(key(5), Owner::Fresh);
        change.verify(&book, &paid, &ledger).unwrap();
        paid.reserve(key(6), &[slot(4, 5, 1)], &[coin(6)]).unwrap();
        ledger.inputs.insert(coin(6), Input::Spendable);
        ledger.owners.insert(key(6), Owner::Fresh);
        assert!(change.verify(&book, &paid, &ledger).is_err());
        assert_eq!(book, initial());
    }
}
