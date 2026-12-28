//! Match a complete payer interval against the authenticated venue order.
//! Positive book records fix individual IDs. No missing record is negative
//! evidence. Keep this verifier common to local and restored observations.
use super::{Hash64, MAX_TRANSFERS};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::market_action) enum Trace {
    Ambiguous,
    Unique(BTreeSet<Hash64>),
}

// Every actual writer must be in the list. Each success advances this
// (market, payer) once, with no gaps or resets. The earliest and latest
// possible positions bound each position of every successful subsequence.
// A missing embedding contradicts the two snapshots. Equal nonces in
// different packets are still different positions.
pub(in crate::market_action) fn consumed(
    rows: &[(Hash64, u64)],
    first: u64,
    end: u64,
    required: &BTreeMap<u64, Hash64>,
) -> Option<Trace> {
    if end.checked_sub(first)? > rows.len() as u64 || rows.len() > MAX_TRANSFERS {
        return None;
    }
    if rows.iter().map(|(id, _)| id).collect::<BTreeSet<_>>().len() != rows.len() {
        return None;
    }
    // Each consumed nonce is used once. Dropping the other candidates
    // at a required nonce preserves exactly the permitted embeddings.
    if required.iter().any(|(&n, &id)| !(first..end).contains(&n) || !rows.contains(&(id, n))) {
        return None;
    }
    let eligible = |&&(id, n): &&(Hash64, u64)| required.get(&n).is_none_or(|&pinned| pinned == id);
    let mut winners = BTreeSet::new();
    let mut next = first;
    for &(id, nonce) in rows.iter().filter(eligible) {
        if nonce == next && next < end {
            if !winners.insert(id) {
                return None;
            }
            next = next.checked_add(1)?;
        }
    }
    if next != end {
        return None;
    }
    for &(id, nonce) in rows.iter().rev().filter(eligible) {
        if next > first && nonce == next - 1 {
            if !winners.contains(&id) {
                return Some(Trace::Ambiguous);
            }
            next -= 1;
        }
    }
    (next == first).then_some(Trace::Unique(winners))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greedy_positions_agree_with_every_small_serial_subsequence() {
        // The oracle enumerates subsets of positions. Deliberately use
        // transaction IDs in reverse order, including identical nonces.
        let h = Hash64::from_u64_word;
        for n in 0usize..=5 {
            for code in 0..4usize.pow(n as u32) {
                let rows: Vec<_> = (0..n).map(|i| (h(10 - i as u64), ((code >> (2 * i)) & 3) as u64)).collect();
                for end in 1..=4 {
                    let mut valid = Vec::new();
                    for mask in 0..(1usize << n) {
                        let chosen = rows.iter().enumerate().filter(|(i, _)| mask & (1usize << *i) != 0);
                        if chosen.clone().map(|(_, row)| row.1).eq(1..end) {
                            valid.push(chosen.map(|(_, row)| row.0).collect::<BTreeSet<_>>());
                        }
                    }
                    for subset in 0..(1usize << n) {
                        let fixed: BTreeMap<_, _> = rows
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| subset & (1usize << *i) != 0)
                            .map(|(_, &(id, nonce))| (nonce, id))
                            .collect();
                        let valid: Vec<_> =
                            valid.iter().filter(|seq| fixed.values().all(|id| seq.contains(id))).cloned().collect();
                        match consumed(&rows, 1, end, &fixed) {
                            None => assert!(valid.is_empty()),
                            Some(Trace::Unique(ids)) => assert_eq!(valid, [ids]),
                            Some(Trace::Ambiguous) => assert!(valid.len() > 1),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn intervals_never_wrap_or_walk_unbounded_gaps() {
        let h = Hash64::from_u64_word;
        let empty = BTreeMap::new();
        let rows = [(h(1), u64::MAX), (h(2), u64::MAX - 1)];
        assert!(matches!(consumed(&rows,u64::MAX-1,u64::MAX,&empty),Some(Trace::Unique(ids)) if ids == BTreeSet::from([h(2)])));
        assert!(consumed(&rows, u64::MAX, 0, &empty).is_none());
        assert!(consumed(&rows, 0, u64::MAX, &empty).is_none());
        assert!(consumed(&[(h(1), 1), (h(1), 1)], 1, 2, &empty).is_none());
    }
}
