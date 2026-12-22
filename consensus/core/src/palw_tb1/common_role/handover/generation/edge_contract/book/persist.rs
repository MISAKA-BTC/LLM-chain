//! Canonical snapshot of one Book. The enclosing ledger authenticates its
//! branch prefix and expected policy. No writer token or undo handle is saved.
//!
//! TB1EBK01, capacity[9], owner/slot/coin counts, then ascending owner IDs.
//! Each owner has a live tag (0 retired, 1 active), slot and coin counts,
//! slots (start, end, load[9]) and outpoints (transaction ID, index).
//! Counts and indices are LE32. Edges and resources are LE64. IDs are raw.
//! Batch order is part of Book equality. Identical slots are additive.

use super::{Batch, Book, Id, MAX_COINS, MAX_OWNERS, MAX_SLOTS, Slot};
use std::io;

const TAG: &[u8; 8] = b"TB1EBK01";
const HEADER: usize = TAG.len() + 9 * 8 + 3 * 4;
const OWNER: usize = 64 + 1 + 2 * 4;
const SLOT: usize = (2 + 9) * 8;
const COIN: usize = 64 + 4;

/// Apply this bound before reading an external length-delimited frame.
pub const MAX_ENCODED_BYTES: usize = HEADER + OWNER * MAX_OWNERS + SLOT * MAX_SLOTS + COIN * MAX_COINS;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let (chunk, rest) = self.0.split_first_chunk::<N>().ok_or_else(invalid)?;
        self.0 = rest;
        Ok(*chunk)
    }

    fn count(&mut self, limit: usize) -> io::Result<usize> {
        let n = usize::try_from(u32::from_le_bytes(self.take()?)).map_err(|_| invalid())?;
        if n > limit {
            return Err(invalid());
        }
        Ok(n)
    }

    fn resources(&mut self) -> io::Result<[u64; 9]> {
        let mut result = [0; 9];
        for amount in &mut result {
            *amount = u64::from_le_bytes(self.take()?);
        }
        Ok(result)
    }
}

impl Book {
    fn encoded_len(&self) -> usize {
        HEADER + OWNER * self.owners.len() + SLOT * self.slots + COIN * self.coins.len()
    }

    /// All retained and retired owners are already in encoded_len.
    pub(crate) fn projected_len(&self, owners: usize, slots: usize, coins: usize) -> Option<usize> {
        if owners > MAX_OWNERS - self.owners.len() || slots > MAX_SLOTS - self.slots || coins > MAX_COINS - self.coins.len() {
            return None;
        }
        Some(self.encoded_len() + OWNER * owners + SLOT * slots + COIN * coins)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        out.extend_from_slice(TAG);
        for amount in self.cap {
            out.extend_from_slice(&amount.to_le_bytes());
        }
        for count in [self.owners.len(), self.slots, self.coins.len()] {
            out.extend_from_slice(&(count as u32).to_le_bytes());
        }
        for (id, entry) in &self.owners {
            out.extend_from_slice(id);
            let Some(batch) = entry else {
                out.extend_from_slice(&[0; 9]);
                continue;
            };
            out.push(1);
            out.extend_from_slice(&(batch.slots.len() as u32).to_le_bytes());
            out.extend_from_slice(&(batch.coins.len() as u32).to_le_bytes());
            for slot in &batch.slots {
                out.extend_from_slice(&slot.start.to_le_bytes());
                out.extend_from_slice(&slot.end.to_le_bytes());
                for amount in slot.load {
                    out.extend_from_slice(&amount.to_le_bytes());
                }
            }
            for (tx, index) in &batch.coins {
                out.extend_from_slice(tx);
                out.extend_from_slice(&index.to_le_bytes());
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        if !(HEADER..=MAX_ENCODED_BYTES).contains(&bytes.len()) || !bytes.starts_with(TAG) {
            return Err(invalid());
        }
        let mut input = Input(&bytes[TAG.len()..]);
        let mut book = Self::new(input.resources()?).map_err(|_| invalid())?;
        let owners = input.count(MAX_OWNERS)?;
        let mut slots = input.count(MAX_SLOTS)?;
        let mut coins = input.count(MAX_COINS)?;
        // Counts are bounded before any multiplication, iteration or allocation.
        if input.0.len() != owners * OWNER + slots * SLOT + coins * COIN {
            return Err(invalid());
        }
        book.slots = slots;
        for _ in 0..owners {
            let id: Id = input.take()?;
            if book.owners.last_key_value().is_some_and(|(last, _)| *last >= id) {
                return Err(invalid());
            }
            let [live] = input.take()?;
            let ns = input.count(slots)?;
            let nc = input.count(coins)?;
            match live {
                0 if ns == 0 && nc == 0 => {
                    book.owners.insert(id, None);
                    continue;
                }
                1 if ns != 0 => {}
                _ => return Err(invalid()),
            }
            slots -= ns;
            coins -= nc;
            let mut batch = Batch {
                slots: Vec::with_capacity(ns),
                coins: Vec::with_capacity(nc),
            };
            for _ in 0..ns {
                let start = u64::from_le_bytes(input.take()?);
                let end = u64::from_le_bytes(input.take()?);
                let load = input.resources()?;
                if start >= end || load == [0; 9] {
                    return Err(invalid());
                }
                batch.slots.push(Slot { start, end, load });
            }
            for _ in 0..nc {
                let coin = (input.take()?, u32::from_le_bytes(input.take()?));
                if !book.coins.insert(coin) {
                    return Err(invalid());
                }
                batch.coins.push(coin);
            }
            book.owners.insert(id, Some(batch));
        }
        if slots != 0 || coins != 0 || !input.0.is_empty() {
            return Err(invalid());
        }
        // Calling reserve per owner would re-sort every accepted prefix.
        // Rebuild the complete half-open calendar with one bounded sweep.
        let mut events = Vec::with_capacity(2 * book.slots);
        for slot in book.owners.values().flatten().flat_map(|batch| batch.slots.iter()) {
            events.push((slot.start, true, &slot.load));
            events.push((slot.end, false, &slot.load));
        }
        events.sort_unstable_by_key(|&(edge, start, _)| (edge, start));
        let mut used = [0u64; 9];
        for (_, start, load) in events {
            for axis in 0..9 {
                used[axis] = if start {
                    used[axis].checked_add(load[axis])
                } else {
                    used[axis].checked_sub(load[axis])
                }
                .ok_or_else(invalid)?;
                if used[axis] > book.cap[axis] {
                    return Err(invalid());
                }
            }
        }
        Ok(book)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Error;
    use super::*;

    fn slot(start: u64, end: u64, n: u64) -> Slot {
        Slot {
            start,
            end,
            load: [n; 9],
        }
    }

    fn rejected(bytes: &[u8]) {
        assert_eq!(Book::decode(bytes).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn empty_book_has_a_fixed_encoding_and_rejects_wrong_frames() {
        let mut bytes = b"TB1EBK01".to_vec();
        for n in 1u64..=9 {
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 12]);
        let book = Book::new([1, 2, 3, 4, 5, 6, 7, 8, 9]).unwrap();
        assert_eq!(book.encode(), bytes);
        assert_eq!(Book::decode(&bytes).unwrap(), book);
        for offset in [80, 84, 88] {
            let mut bad = bytes.clone();
            bad[offset..offset + 4].fill(255);
            rejected(&bad);
        }
        let mut bad = bytes.clone();
        bad[8..80].fill(0);
        rejected(&bad);
        bytes[7] = b'2';
        rejected(&bytes);
        rejected(&vec![0; MAX_ENCODED_BYTES + 1]);
    }

    #[test]
    fn unsorted_batches_tombstones_and_spent_indices_round_trip() {
        let mut book = Book::new([u64::MAX; 9]).unwrap();
        let (a, b) = ([1; 64], [2; 64]);
        let slots = [slot(8, u64::MAX, u64::MAX), slot(0, 8, u64::MAX)];
        let coins = [(b, u32::MAX), (a, 0)];
        book.reserve(b, &slots, &coins).unwrap();
        book.release(b).unwrap();
        book.reserve(a, &slots, &coins).unwrap();
        let bytes = book.encode();
        let mut restored = Book::decode(&bytes).unwrap();
        assert_eq!(restored, book);
        assert_eq!(restored.encode(), bytes);
        assert_eq!(restored.release(b), Err(Error::NotReserved));
        assert_eq!(restored.reserve(b, &slots, &[]), Err(Error::OwnerUsed));
        assert_eq!(restored.reserve([3; 64], &slots, &coins), Err(Error::CoinInUse));
        restored.release(a).unwrap();
        restored.reserve([3; 64], &slots, &coins).unwrap();
        for end in 0..bytes.len() {
            rejected(&bytes[..end]);
        }
        let mut bad = bytes;
        bad.push(0);
        rejected(&bad);
    }

    #[test]
    fn noncanonical_owners_counts_coins_and_slots_are_rejected() {
        let mut book = Book::new([2; 9]).unwrap();
        for i in [2, 1] {
            book.reserve([i; 64], &[slot(0, 1, 1)], &[([7; 64], u32::from(i))]).unwrap();
        }
        let bytes = book.encode();
        let second = HEADER + OWNER + SLOT + COIN;
        assert_eq!(bytes[HEADER], 1);
        for (start, len, byte) in [
            (second, 64, 1),
            (second, 64, 0),
            (HEADER + 64, 1, 0),
            (HEADER + 64, 1, 2),
            (HEADER + 65, 4, 0),
            (second + 65, 4, 255),
            (second + 69, 4, 255),
            (HEADER + OWNER + 8, 8, 0),
            (HEADER + OWNER + 16, 72, 0),
            (second + OWNER + SLOT + 64, 1, 1),
        ] {
            let mut bad = bytes.clone();
            bad[start..start + len].fill(byte);
            rejected(&bad);
        }
        book.release([1; 64]).unwrap();
        let mut bad = book.encode();
        bad[HEADER + 64] = 1;
        rejected(&bad);
    }

    #[test]
    fn overlapping_slots_are_charged_once_each_across_owners_and_within_a_batch() {
        let mut book = Book::new([3; 9]).unwrap();
        book.reserve([1; 64], &[slot(10, 11, 1); 2], &[]).unwrap();
        book.reserve([2; 64], &[slot(9, 12, 1)], &[]).unwrap();
        let bytes = book.encode();
        assert_eq!(Book::decode(&bytes).unwrap(), book);
        for axis in 0..9 {
            let mut bad = bytes.clone();
            bad[8 + axis * 8] = 2;
            rejected(&bad);
            let mut overflow = bytes.clone();
            overflow[8 + axis * 8..16 + axis * 8].fill(255);
            let at = HEADER + OWNER + 16 + axis * 8;
            overflow[at..at + 8].fill(255);
            rejected(&overflow);
        }
    }

    #[test]
    fn exact_global_bounds_round_trip_without_expanding_the_horizon() {
        let mut book = Book::new([MAX_SLOTS as u64; 9]).unwrap();
        let all = vec![slot(0, u64::MAX, 1); MAX_SLOTS];
        let coins: Vec<_> = (0..MAX_COINS as u32).map(|n| ([7; 64], n)).collect();
        for n in 1..MAX_OWNERS {
            let mut id = [0; 64];
            id[..4].copy_from_slice(&(n as u32).to_be_bytes());
            book.reserve(id, &all[..1], &[]).unwrap();
            book.release(id).unwrap();
        }
        book.reserve([0; 64], &all, &coins).unwrap();
        let bytes = book.encode();
        assert_eq!(bytes.len(), MAX_ENCODED_BYTES);
        assert_eq!(Book::decode(&bytes).unwrap(), book);
    }
}
