//! RFC-0006 §4.1. One ROLE permutation, fixed registration windows and
//! pre-service vacancies only. No payments, signatures or starts are granted
//! here. The caller authenticates the release, original terms, selected branch
//! and each personal registration (including current funding and eligibility).
use super::{CommonRoleSeat, Hash64, Tb1BeaconSeed, digest, intent, rank};
use borsh::{BorshDeserialize, BorshSerialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Position {
    pub daa: u64,
    pub blue: u64,
    pub edge: u64,
}

impl Position {
    pub fn reached(&self, bound: Position) -> bool {
        self.daa >= bound.daa && self.blue >= bound.blue && self.edge >= bound.edge
    }

    /// A selected child advances Blue by at least one per edge. DAA may stay flat.
    fn follows(&self, earlier: Position) -> bool {
        self.reached(earlier)
            && (self == &earlier || (self.edge > earlier.edge && self.blue - earlier.blue >= self.edge - earlier.edge))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Window {
    pub open: Position,
    pub close: Position,
}

impl Window {
    pub fn contains(&self, at: Position) -> bool {
        at.reached(self.open) && !self.expired(at)
    }

    pub fn expired(&self, at: Position) -> bool {
        at.daa >= self.close.daa || at.blue >= self.close.blue || at.edge >= self.close.edge
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Roster {
    pub round: Hash64,
    pub freeze: Hash64,
    pub ranked: Vec<CommonRoleSeat>,
    pub windows: Vec<Window>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Registration {
    pub slot: u8,
    pub seat: CommonRoleSeat,
    /// Commitment to the four purpose keys of this candidate.
    pub keys: Hash64,
    pub accepted: Position,
    pub block: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Vacancy {
    pub slot: u8,
    pub rank: u32,
    pub window: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub enum Status {
    /// This window has not expired. Check contains() before sending.
    Waiting(u32),
    Complete,
    Exhausted,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Outcome {
    pub status: Status,
    /// All indices (seats, ranks, windows) are zero-based.
    pub ranks: [u32; 4],
    pub registered: [Option<Registration>; 4],
    pub next_reserve: u32,
    pub vacancies: Vec<Vacancy>,
}

impl Roster {
    /// Use the verified round's own release. Never use a previous assignment's
    /// first four seats as the population or construct another seed for retries.
    pub fn draw(
        round: Hash64,
        freeze: Hash64,
        seed: &Tb1BeaconSeed,
        candidates: &[CommonRoleSeat],
        windows: Vec<Window>,
    ) -> Result<Self, &'static str> {
        if candidates.windows(2).any(|w| w[0].operator >= w[1].operator) {
            return Err("noncanonical frozen ROLE candidates");
        }
        let mut roster = Self { round, freeze, ranked: candidates.to_vec(), windows };
        roster.validate()?;
        rank(&mut roster.ranked, round, freeze, seed.as_bytes());
        Ok(roster)
    }

    fn validate(&self) -> Result<(), &'static str> {
        if self.round == Hash64::default()
            || self.freeze == Hash64::default()
            || self.ranked.len() < 4
            || u32::try_from(self.ranked.len()).is_err()
        {
            return Err("invalid ROLE draw or insufficient candidates");
        }
        let mut operators = BTreeSet::new();
        let mut bonds = BTreeSet::new();
        if self.ranked.iter().any(|s| s.operator == Hash64::default() || !operators.insert(s.operator) || !bonds.insert(s.bond)) {
            return Err("invalid or duplicate ROLE operator or bond");
        }
        if self.windows.is_empty()
            || u32::try_from(self.windows.len()).is_err()
            || self.windows.iter().any(|w| !w.contains(w.open))
            || self
                .windows
                .windows(2)
                .any(|w| !w[1].open.reached(w[0].open) || !w[1].close.reached(w[0].close) || !w[0].expired(w[1].open))
        {
            return Err("missing, empty or overlapping ROLE registration windows");
        }
        Ok(())
    }

    /// Reorder the frozen consent keys with the same permutation as their owners.
    pub fn ranked_keys(&self, candidates: &[CommonRoleSeat], keys: &[[Hash64; 4]]) -> Result<Vec<Hash64>, &'static str> {
        self.validate()?;
        if candidates.len() != self.ranked.len()
            || keys.len() != candidates.len()
            || candidates.windows(2).any(|w| w[0].operator >= w[1].operator)
        {
            return Err("inconsistent ROLE consent roster");
        }
        let mut seen = BTreeSet::new();
        if keys.iter().flatten().any(|k| *k == Hash64::default() || !seen.insert(*k)) {
            return Err("missing or conflicting ROLE consent keys");
        }
        self.ranked
            .iter()
            .map(|seat| {
                let index = candidates
                    .binary_search_by_key(&seat.operator, |row| row.operator)
                    .ok()
                    .filter(|&i| candidates[i] == *seat)
                    .ok_or("ROLE ranking differs from consent")?;
                Ok(intent::key_id(&keys[index]))
            })
            .collect()
    }

    fn validate_keys(&self, ranked_keys: &[Hash64]) -> Result<(), &'static str> {
        let mut seen = BTreeSet::new();
        if ranked_keys.len() != self.ranked.len() || ranked_keys.iter().any(|k| *k == Hash64::default() || !seen.insert(*k)) {
            return Err("inconsistent ranked ROLE keys");
        }
        Ok(())
    }

    /// Binds the complete post-release order, all keys, and the original windows
    /// for the conditional plan. Its domain fixes the seat-order rule below.
    pub fn commitment(&self, ranked_keys: &[Hash64]) -> Result<Hash64, &'static str> {
        self.validate()?;
        self.validate_keys(ranked_keys)?;
        let encoded = borsh::to_vec(&(self, ranked_keys)).map_err(|_| "ROLE promotion encoding")?;
        Ok(digest(b"MISAKA/TB1/common-role/promotion/v1", &encoded))
    }

    /// Commitment for the selected registration index. Persist the empty root
    /// at release, then update it in the same reversible change as each original.
    /// An accepted block, position, slot and personal binding identify each
    /// receipt. The stable tip and the derived vacancy cursor advance independently.
    pub fn registration_root(
        &self,
        transition: Hash64,
        ranked_keys: &[Hash64],
        registrations: &[Registration],
    ) -> Result<Hash64, &'static str> {
        if transition == Hash64::default() {
            return Err("missing ROLE transition key");
        }
        let ranking = self.commitment(ranked_keys)?;
        let mut slots = [None; 4];
        if !registrations.is_empty() {
            if registrations.len() > slots.len() {
                return Err("too many ROLE registrations");
            }
            // Check the accepted prefix through its last receipt. This does not
            // supply a stable cut for vacancy decisions or for a committee start.
            let last = registrations.iter().map(|r| r.accepted).max_by_key(|p| p.edge);
            slots = self.replay_bound(last, registrations, ranked_keys)?.registered;
        }
        let bytes = borsh::to_vec(&(transition, ranking, slots)).map_err(|_| "ROLE registration index encoding")?;
        Ok(digest(b"MISAKA/TB1/common-role/registrations/v1", &bytes))
    }

    /// The expected root must be read independently from the authenticated
    /// selected index, never recomputed from the available receipt subset.
    pub fn reopen(
        &self,
        transition: Hash64,
        ranked_keys: &[Hash64],
        registrations: &[Registration],
        expected_root: Hash64,
        stable: Option<Position>,
    ) -> Result<Outcome, &'static str> {
        if expected_root == Hash64::default() || self.registration_root(transition, ranked_keys, registrations)? != expected_root {
            return Err("missing or inconsistent selected ROLE registration index");
        }
        self.replay_bound(stable, registrations, ranked_keys)
    }

    pub fn replay_bound(
        &self,
        stable: Option<Position>,
        registrations: &[Registration],
        ranked_keys: &[Hash64],
    ) -> Result<Outcome, &'static str> {
        self.validate_keys(ranked_keys)?;
        let result = self.replay(stable, registrations)?;
        for (rank, row) in result.ranks.iter().zip(result.registered) {
            if row.is_some_and(|r| r.keys != ranked_keys[*rank as usize]) {
                return Err("ROLE registration differs from frozen keys");
            }
        }
        Ok(result)
    }

    /// Replay the complete set of valid registrations through a stable selected
    /// position. Pass None for a missing or disputed prefix, including missing
    /// receipts. A timeout or absence from a worker's cache cannot supply this cut.
    pub fn replay(&self, stable: Option<Position>, registrations: &[Registration]) -> Result<Outcome, &'static str> {
        let cut = stable.ok_or("unavailable stable ROLE registration history")?;
        self.validate()?;
        if registrations.len() > 4 {
            return Err("too many ROLE registrations");
        }
        let mut pending = [None; 4];
        for (i, r) in registrations.iter().enumerate() {
            if r.slot >= 4
                || r.block == Hash64::default()
                || r.keys == Hash64::default()
                || !cut.follows(r.accepted)
                || pending[usize::from(r.slot)].replace(*r).is_some()
            {
                return Err("invalid, unstable or duplicate ROLE registration");
            }
            for prior in &registrations[..i] {
                if prior.keys == r.keys
                    || (prior.block == r.block) != (prior.accepted == r.accepted)
                    || (!prior.accepted.follows(r.accepted) && !r.accepted.follows(prior.accepted))
                {
                    return Err("inconsistent ROLE registration history");
                }
            }
        }
        let mut out =
            Outcome { status: Status::Exhausted, ranks: [0, 1, 2, 3], registered: [None; 4], next_reserve: 4, vacancies: Vec::new() };
        for (index, window) in self.windows.iter().enumerate() {
            let mut missing = 0usize;
            for (slot, row) in pending.iter_mut().enumerate() {
                if out.registered[slot].is_some() {
                    continue;
                }
                let rank = out.ranks[slot];
                if let Some(registration) = row.filter(|r| window.contains(r.accepted)) {
                    if registration.seat != self.ranked[rank as usize] {
                        return Err("ROLE registration skipped or displaced a candidate");
                    }
                    out.registered[slot] = row.take();
                } else {
                    missing += 1;
                }
            }
            if missing == 0 {
                out.status = Status::Complete;
                break;
            }
            if !window.expired(cut) {
                out.status = Status::Waiting(index as u32);
                break;
            }
            for slot in 0..4 {
                if out.registered[slot].is_some() {
                    continue;
                }
                out.vacancies.push(Vacancy { slot: slot as u8, rank: out.ranks[slot], window: index as u32 });
            }
            // Never partially assign a batch that cannot produce four seats.
            if index + 1 == self.windows.len() || self.ranked.len() - (out.next_reserve as usize) < missing {
                break;
            }
            for slot in 0..4 {
                if out.registered[slot].is_some() {
                    continue;
                }
                out.ranks[slot] = out.next_reserve;
                out.next_reserve += 1;
            }
        }
        if pending.iter().any(Option::is_some) {
            return Err("ROLE registration outside authorized windows");
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
