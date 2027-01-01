//! Finite, branch-local reservation book for the selected-edge trial.
//!
//! Install the existing Court and ROLE duties before proposing paid work.
//! A call adds an entire owner's batch or nothing. No owner can evict an
//! earlier one. The caller owns the branch snapshot and release authority.
//! Bounds below limit this in-memory trial, not network policy.

pub mod branch;
mod funded;
pub mod persist;
pub(crate) mod reopen;
pub(crate) mod rollover;

use std::collections::{BTreeMap, BTreeSet};

pub type Id = [u8; 64];
type Coin = (Id, u32);

// Retired IDs count toward the lifetime bound of this book. Never discard
// a tombstone to make room for another assignment.
pub const MAX_OWNERS: usize = 4096;
pub const MAX_SLOTS: usize = 16384;
pub const MAX_COINS: usize = 16384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    EmptyCapacity,
    InvalidSlot,
    Limit,
    OwnerUsed,
    NotReserved,
    CoinInUse,
    Overflow,
    Capacity { edge: u64, axis: usize },
}

/// Absolute selected-edge interval [start, end). The nine columns are marker,
/// bytes, compute, transient, storage, verification, IO, transport and stock.
/// Stock occupies each covered edge, including retention after service ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub start: u64,
    pub end: u64,
    pub load: [u64; 9],
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Batch {
    slots: Vec<Slot>,
    coins: Vec<Coin>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    cap: [u64; 9],
    owners: BTreeMap<Id, Option<Batch>>,
    coins: BTreeSet<Coin>,
    slots: usize,
}

impl Book {
    pub fn new(cap: [u64; 9]) -> Result<Self, Error> {
        // A zero column forbids consumption of just that resource.
        if cap == [0; 9] {
            return Err(Error::EmptyCapacity);
        }
        Ok(Self {
            cap,
            owners: BTreeMap::new(),
            coins: BTreeSet::new(),
            slots: 0,
        })
    }

    /// The generic book may model several markers, but a contract with
    /// exclusive freeze edges must share a single marker ceiling.
    pub(crate) fn exclusive_marker_limit(&self) -> bool {
        self.cap[0] == 1
    }

    /// Residual capacity at each change of the existing calendar. The
    /// prefix at zero also handles empty books. A persistent stock hold
    /// must not expand the calendar out to u64::MAX. This view changes
    /// neither the encoded book nor the admission order of earlier owners.
    pub(crate) fn remaining_by_edge(&self) -> Result<BTreeMap<u64, [u64; 9]>, Error> {
        let mut events = Vec::with_capacity(self.slots * 2);
        for slot in self.owners.values().flatten().flat_map(|batch| &batch.slots) {
            events.push((slot.start, true, &slot.load));
            events.push((slot.end, false, &slot.load));
        }
        events.sort_unstable_by_key(|&(edge, start, _)| (edge, start));
        let mut remaining = self.cap;
        let mut calendar = BTreeMap::from([(0, remaining)]);
        for (edge, start, load) in events {
            for (room, amount) in remaining.iter_mut().zip(load) {
                *room = if start { room.checked_sub(*amount) } else { room.checked_add(*amount) }.ok_or(Error::Overflow)?;
            }
            calendar.insert(edge, remaining);
        }
        Ok(calendar)
    }

    pub fn contains(&self, owner: Id) -> bool {
        matches!(self.owners.get(&owner), Some(Some(_)))
    }

    pub fn reserve(&mut self, owner: Id, slots: &[Slot], coins: &[(Id, u32)]) -> Result<(), Error> {
        self.reserve_from(owner, slots, coins, 0, self.cap)
    }

    /// Apply the live ceiling only from the first future edge. Historical
    /// slots remain byte-identical, including intervals crossing the cut.
    pub(super) fn reserve_from(
        &mut self, owner: Id, slots: &[Slot], coins: &[(Id, u32)], first: u64, room: [u64; 9],
    ) -> Result<(), Error> {
        if self.owners.contains_key(&owner) {
            return Err(Error::OwnerUsed);
        }
        // Bound both scratch space and retained state before traversing or
        // copying caller data. The edge horizon itself is never expanded.
        if self.owners.len() >= MAX_OWNERS || slots.len() > MAX_SLOTS - self.slots || coins.len() > MAX_COINS - self.coins.len() {
            return Err(Error::Limit);
        }
        if slots.is_empty() || slots.iter().any(|s| s.start < first || s.start >= s.end || s.load == [0; 9]) {
            return Err(Error::InvalidSlot);
        }
        let mut incoming = BTreeSet::new();
        for &coin in coins {
            if self.coins.contains(&coin) || !incoming.insert(coin) {
                return Err(Error::CoinInUse);
            }
        }

        let count = self.slots + slots.len();
        let mut events = Vec::with_capacity(2 * count);
        let prior = self.owners.values().flatten().flat_map(|batch| batch.slots.iter());
        for slot in prior.chain(slots.iter()) {
            if slot.end <= first { continue; }
            events.push((slot.start.max(first), true, &slot.load));
            events.push((slot.end, false, &slot.load));
        }
        // End before start at an equal boundary. Process each delta directly
        // so a full u64 capacity may be released and reused at the same edge.
        events.sort_unstable_by_key(|&(edge, start, _)| (edge, start));
        let mut used = [0u64; 9];
        for (edge, start, load) in events {
            for axis in 0..9 {
                used[axis] = if start {
                    used[axis].checked_add(load[axis])
                } else {
                    used[axis].checked_sub(load[axis])
                }
                .ok_or(Error::Overflow)?;
                if used[axis] > self.cap[axis].min(room[axis]) {
                    return Err(Error::Capacity { edge, axis });
                }
            }
        }

        let batch = Batch {
            slots: slots.to_vec(),
            coins: coins.to_vec(),
        };
        self.owners.insert(owner, Some(batch));
        self.coins.extend(incoming);
        self.slots = count;
        Ok(())
    }

    pub fn release(&mut self, owner: Id) -> Result<(), Error> {
        let batch = self.owners.get_mut(&owner).and_then(Option::take).ok_or(Error::NotReserved)?;
        self.slots -= batch.slots.len();
        for coin in batch.coins {
            self.coins.remove(&coin);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(start: u64, end: u64, axis: usize, n: u64) -> Slot {
        let mut load = [0; 9];
        load[axis] = n;
        Slot { start, end, load }
    }

    #[test]
    fn paid_batch_preserves_court_role_and_every_input_on_failure() {
        let mut book = Book::new([500_000; 9]).unwrap();
        let (court, role, paid) = ([1; 64], [2; 64], [3; 64]);
        book.reserve(court, &[slot(935, 937, 3, 344_336)], &[(court, 0)]).unwrap();
        book.reserve(role, &[slot(100, 990, 8, 500_000)], &[(role, 1)]).unwrap();
        let old = book.clone();
        let group = [slot(200, 201, 0, 1), slot(936, 940, 3, 111_852), slot(936, 940, 3, 87_072)];
        assert_eq!(
            book.reserve(paid, &group, &[(paid, 0)]),
            Err(Error::Capacity { edge: 936, axis: 3 })
        );
        assert_eq!(book, old);
        assert_eq!(
            book.reserve(paid, &[slot(989, 991, 8, 1)], &[(paid, 0)]),
            Err(Error::Capacity { edge: 989, axis: 8 })
        );
        assert_eq!(book, old);
        book.reserve(paid, &[group[0]], &[(paid, 0)]).unwrap();
        assert!(book.contains(court) && book.contains(role) && book.contains(paid));
    }

    #[test]
    fn half_open_boundaries_and_overflow_on_every_axis() {
        for axis in 0..9 {
            let mut book = Book::new([u64::MAX; 9]).unwrap();
            let first = slot(0, 10, axis, u64::MAX);
            let last = slot(10, u64::MAX, axis, u64::MAX);
            book.reserve([1; 64], &[last, first], &[]).unwrap();
            let old = book.clone();
            assert_eq!(book.reserve([2; 64], &[slot(9, 11, axis, 1)], &[]), Err(Error::Overflow));
            assert_eq!(book, old);
        }
    }

    #[test]
    fn coins_are_exclusive_until_release_and_retired_ids_cannot_return() {
        let mut book = Book::new([1; 9]).unwrap();
        let (a, b, tx) = ([1; 64], [2; 64], [3; 64]);
        let batch = [slot(1, 3, 0, 1)];
        let other = [slot(3, 4, 0, 1)];
        book.reserve(a, &batch, &[(tx, 1)]).unwrap();
        let old = book.clone();
        assert_eq!(book.reserve(b, &other, &[(tx, 2), (tx, 1)]), Err(Error::CoinInUse));
        assert_eq!(book.reserve(b, &other, &[(tx, 2), (tx, 2)]), Err(Error::CoinInUse));
        assert_eq!(book.reserve(a, &other, &[]), Err(Error::OwnerUsed));
        assert_eq!(book.release(b), Err(Error::NotReserved));
        assert_eq!(book, old);
        book.release(a).unwrap();
        assert!(!book.contains(a));
        let retired = book.clone();
        assert_eq!(book.release(a), Err(Error::NotReserved));
        assert_eq!(book.reserve(a, &batch, &[]), Err(Error::OwnerUsed));
        assert_eq!(book, retired);
        book.reserve(b, &batch, &[(tx, 1), (tx, 2)]).unwrap();
        assert!(old.contains(a) && !old.contains(b));
    }

    #[test]
    fn invalid_or_oversize_inputs_do_not_consume_an_owner() {
        assert_eq!(Book::new([0; 9]), Err(Error::EmptyCapacity));
        let mut cap = [1; 9];
        cap[1] = 0;
        let mut book = Book::new(cap).unwrap();
        let old = book.clone();
        let a = [1; 64];
        let good = slot(0, 1, 0, 1);
        for bad in [slot(1, 1, 0, 1), slot(3, 1, 0, 1), slot(0, 1, 0, 0)] {
            assert_eq!(book.reserve(a, &[good, bad], &[]), Err(Error::InvalidSlot));
        }
        assert_eq!(book.reserve(a, &[], &[]), Err(Error::InvalidSlot));
        assert_eq!(
            book.reserve(a, &[slot(0, 1, 1, 1)], &[]),
            Err(Error::Capacity { edge: 0, axis: 1 })
        );
        assert_eq!(book.reserve(a, &vec![good; MAX_SLOTS + 1], &[]), Err(Error::Limit));
        assert_eq!(book.reserve(a, &[good], &vec![(a, 0); MAX_COINS + 1]), Err(Error::Limit));
        assert_eq!(book, old);
    }
}
