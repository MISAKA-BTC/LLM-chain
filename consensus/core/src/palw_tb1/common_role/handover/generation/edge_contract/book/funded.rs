//! Read current ROLE and paid outpoints and paid carriers of a replayed projection.
//! The selected ledger still has to establish ownership, spendability and
//! freedom from other obligations at the point of use.
use super::{Book, Id, Slot, reopen::Terms};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent TB1 paid follow-on reservation")
}

impl Book {
    /// Canonical live outpoints, including earlier owners with unfinished
    /// obligations. The live index is rebuilt by checked snapshot decoding.
    pub(crate) fn locked_inputs(&self) -> impl ExactSizeIterator<Item = (Id, u32)> + '_ {
        self.coins.iter().copied()
    }

    /// Inspect exactly the newly reserved batches. Historical obligations
    /// may already have spent their coins and must not be checked as new.
    pub(crate) fn check_new_inputs(
        &self,
        role: Id,
        base: u64,
        terms: Terms,
        mut inspect: impl FnMut(Id, Id, u32) -> io::Result<()>,
    ) -> io::Result<()> {
        if !self.exclusive_marker_limit() {
            return Err(invalid());
        }
        self.check_recorded_windows(role, base, terms)?;
        for owner in std::iter::once(role).chain(terms.paid.map(|(owner, _, _)| owner)) {
            let batch = self.owners.get(&owner).and_then(Option::as_ref).ok_or_else(invalid)?;
            for &(id, index) in &batch.coins {
                if !self.coins.contains(&(id, index)) {
                    return Err(invalid());
                }
                inspect(owner, id, index)?;
            }
        }
        Ok(())
    }

    /// Supply the selected assignment, absolute base and replayed terms.
    /// Only the windows and loads can be recovered from the book itself.
    /// Preserve the committed order of Original, G14, Final and of all coins.
    pub(crate) fn funded_follow_on(&self, role: Id, base: u64, terms: Terms, owner: Id) -> io::Result<([Slot; 3], &[(Id, u32)])> {
        let (paid, _, _) = terms.paid.ok_or_else(invalid)?;
        if paid != owner || !self.exclusive_marker_limit() {
            return Err(invalid());
        }
        self.check_recorded_windows(role, base, terms)?;
        let batch = self.owners.get(&owner).and_then(Option::as_ref).ok_or_else(invalid)?;
        // reserve and decode enforce global outpoint uniqueness. Check the
        // live index without cloning the book or removing any reservations.
        if batch.coins.iter().any(|coin| !self.coins.contains(coin)) {
            return Err(invalid());
        }
        let follow_on = batch.slots.get(10..13).ok_or_else(invalid)?.try_into().map_err(|_| invalid())?;
        Ok((follow_on, &batch.coins))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Funding, Header, Lane, Paid, Service, begin};
    use super::*;

    const BASE: u64 = 930;
    const ROLE: Id = [31; 64];
    const PAID: Id = [32; 64];
    const COURT: Id = [33; 64];
    const COINS: [(Id, u32); 2] = [([41; 64], 7), ([41; 64], 2)];
    const DUTY: Slot = Slot { start: BASE + 1, end: BASE + 300, load: [0, 0, 0, 0, 0, 0, 0, 0, 1] };

    fn service(start: u64, first: u64, last: u64, release: u64) -> Service {
        let mut demand = [[0, 1, 1, 1, 1, 1, 1, 1, 0]; 5];
        demand[4][0] = 1;
        Service {
            lane: Lane {
                start_edges: start,
                phase_edges: [48, 16, 16, 16],
                min_blue: [1; 6],
                freeze_from_daa: 11,
                release_daa: release,
                end_daa: release + 1,
                max_edges: last,
            },
            first_freeze: first,
            rates: [1; 4],
            demand,
        }
    }

    fn fixture() -> (Book, Terms, [Slot; 3]) {
        let mut cap = [200; 9];
        cap[0] = 1;
        let mut book = Book::new(cap).unwrap();
        book.reserve(COURT, &[DUTY], &[(COINS[0].0, 3)]).unwrap();
        let header = Header { block: [2; 64], parent: [1; 64], blue: 100, daa: 10 };
        let role = service(40, 140, 142, 90);
        let exec = service(1, 101, 102, 65);
        let panel = service(1, 112, 113, 70);
        let follow_on = [(110, 111), (121, 124), (125, 127)].map(|(start, end)| Slot {
            start: BASE + start,
            end: BASE + end,
            load: [1, start, 2, 3, 4, 5, 6, 7, 8],
        });
        let funding = Funding { owner: ROLE, coins: &[(COINS[0].0, 1)], duties: &[DUTY] };
        let paid = Paid { exec, panel, funding: Funding { owner: PAID, coins: &COINS, duties: &[DUTY] }, follow_on };
        assert!(begin(&mut book, header, BASE, role, funding, Some(paid)).unwrap().paid.unwrap().is_some());
        (book, Terms { role, paid: Some((PAID, exec, panel)) }, follow_on)
    }

    #[test]
    fn successor_must_preserve_both_batches_and_every_locked_input() {
        let (prior, _, _) = fixture();
        let mut live = prior.clone();
        let owners = [ROLE, PAID];
        assert!(live.retains_batches(&prior, owners));
        assert!(!live.retains_batches(&prior, [ROLE, ROLE]));
        for owner in owners {
            let mut released = prior.clone();
            released.release(owner).unwrap();
            assert!(!released.retains_batches(&prior, owners));
        }
        live.owners.get_mut(&PAID).unwrap().as_mut().unwrap().slots[10].load[1] += 1;
        assert!(!live.retains_batches(&prior, owners));
        live = prior.clone();
        live.coins.remove(&COINS[0]);
        assert!(!live.retains_batches(&prior, owners));
    }

    #[test]
    fn retained_inputs_remain_exclusive_across_reload_and_undo() {
        let (mut book, _, _) = fixture();
        let before = book.encode();
        let locked = |b: &Book| b.locked_inputs().map(|(_, i)| i).collect::<Vec<_>>();
        assert_eq!(locked(&book), [1, 2, 3, 7]);
        assert_eq!(locked(&Book::decode(&before).unwrap()), [1, 2, 3, 7]);
        // Releasing one owner must not unlock another output of the same tx.
        book.release(PAID).unwrap();
        assert_eq!(locked(&Book::decode(&book.encode()).unwrap()), [1, 3]);
        assert!(book.reserve([98; 64], &[DUTY], &[(COINS[0].0, 3)]).is_err());
        assert_eq!(locked(&book), [1, 3]);
        assert_eq!(locked(&Book::decode(&before).unwrap()), [1, 2, 3, 7]);
    }

    #[test]
    fn new_funding_checks_role_even_when_paid_is_absent_and_excludes_old_court() {
        let (mut book, mut terms, _) = fixture();
        let role_coin = (COINS[0].0, 1);
        for denied in [role_coin, COINS[0], COINS[1]] {
            assert!(
                book.check_new_inputs(ROLE, BASE, terms, |_, id, index| {
                    if (id, index) == denied { Err(invalid()) } else { Ok(()) }
                })
                .is_err()
            );
        }
        let mut seen = Vec::new();
        book.check_new_inputs(ROLE, BASE, terms, |owner, id, index| {
            assert_eq!(owner, if seen.is_empty() { ROLE } else { PAID });
            seen.push((id, index));
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, [role_coin, COINS[0], COINS[1]]);
        book.release(PAID).unwrap();
        terms.paid = None;
        assert!(book.check_new_inputs(ROLE, BASE, terms, |_, _, _| Err(invalid())).is_err());
        book.check_new_inputs(ROLE, BASE, terms, |_, id, index| {
            assert_eq!((id, index), role_coin);
            Ok(())
        })
        .unwrap();
        assert!(book.coins.remove(&role_coin));
        assert!(book.check_new_inputs(ROLE, BASE, terms, |_, _, _| Ok(())).is_err());
    }

    #[test]
    fn recovered_absolute_slots_and_only_paid_outpoints_in_committed_order() {
        let (book, terms, windows) = fixture();
        let mut restored = Book::decode(&book.encode()).unwrap();
        let (slots, coins) = restored.funded_follow_on(ROLE, BASE, terms, PAID).unwrap();
        assert_eq!(slots, windows);
        assert_eq!(coins, COINS.as_slice());
        assert!(std::ptr::eq(coins, restored.owners[&PAID].as_ref().unwrap().coins.as_slice()));
        assert!(restored.reserve([99; 64], &[DUTY], &COINS).is_err());
        assert_eq!(restored, book);
    }

    #[test]
    fn requires_both_current_batches_exact_owners_and_absolute_base() {
        let (book, terms, _) = fixture();
        for (role, base, owner) in [
            (ROLE, BASE, COURT),
            (ROLE, BASE, ROLE),
            (COURT, BASE, PAID),
            (PAID, BASE, PAID),
            (ROLE, BASE - 1, PAID),
            (ROLE, u64::MAX, PAID),
        ] {
            assert!(book.funded_follow_on(role, base, terms, owner).is_err());
        }
        for owner in [ROLE, PAID] {
            let mut retired = book.clone();
            retired.release(owner).unwrap();
            assert!(retired.funded_follow_on(ROLE, BASE, terms, PAID).is_err());
        }
        assert!(book.funded_follow_on(ROLE, BASE, Terms { paid: None, ..terms }, PAID).is_err());
        let mut foreign = terms;
        foreign.paid.as_mut().unwrap().0 = COURT;
        assert!(book.funded_follow_on(ROLE, BASE, foreign, PAID).is_err());
    }

    #[test]
    fn rechecks_all_service_loads_and_observation_windows_before_export() {
        let (book, terms, _) = fixture();
        for lane in 0..3 {
            let mut altered = terms;
            let (_, exec, panel) = altered.paid.as_mut().unwrap();
            let service = match lane {
                0 => exec,
                1 => panel,
                _ => &mut altered.role,
            };
            service.demand[2][8] += 1;
            assert!(book.funded_follow_on(ROLE, BASE, altered, PAID).is_err());
        }
        // Still disjoint, but no observing child between G14 and Final.
        let mut invalid_gap = book.clone();
        invalid_gap.owners.get_mut(&PAID).unwrap().as_mut().unwrap().slots[12].start = BASE + 124;
        let decoded = Book::decode(&invalid_gap.encode()).unwrap();
        assert!(decoded.funded_follow_on(ROLE, BASE, terms, PAID).is_err());
        let mut shared = book.clone();
        shared.cap[0] = 2;
        assert!(shared.funded_follow_on(ROLE, BASE, terms, PAID).is_err());
        let mut unindexed = book;
        assert!(unindexed.coins.remove(&COINS[1]));
        assert!(unindexed.funded_follow_on(ROLE, BASE, terms, PAID).is_err());
    }
}

impl Book {
    pub(crate) fn retains_batches(&self, prior: &Book, owners: [Id; 2]) -> bool {
        owners[0] != owners[1]
            && self.exclusive_marker_limit()
            && owners.into_iter().all(|owner| {
                let Some(Some(batch)) = prior.owners.get(&owner) else { return false };
                self.owners.get(&owner).and_then(Option::as_ref) == Some(batch)
                    && batch.coins.iter().all(|coin| self.coins.contains(coin))
            })
    }
}
