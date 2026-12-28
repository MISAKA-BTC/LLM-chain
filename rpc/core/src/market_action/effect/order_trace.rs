//! Match a complete payer interval against the authenticated venue order.
//! Positive book records fix individual IDs. No missing record is negative
//! evidence. Keep this verifier common to local and restored observations.
use super::{Hash64, MAX_TRANSFERS};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::market_action) enum Trace {
    // A tie at one nonce need not affect another. Each entry is
    // always used, never used or undecided (None).
    Ambiguous(BTreeMap<Hash64, Option<bool>>),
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
    let supplied: BTreeMap<_, _> = rows.iter().copied().collect();
    if supplied.len() != rows.len() || required.len() > rows.len() {
        return None;
    }
    // Each consumed nonce is used once. Dropping the other candidates
    // at a required nonce preserves exactly the permitted embeddings.
    if required.iter().any(|(&n, &id)| !(first..end).contains(&n) || supplied.get(&id) != Some(&n)) {
        return None;
    }
    let eligible = |id, n| required.get(&n).is_none_or(|&pinned| pinned == id);
    let mut bounds = BTreeMap::new();
    let mut next = first;
    for (i, &(id, n)) in rows.iter().enumerate() {
        if n == next && next < end && eligible(id, n) {
            bounds.insert(n, (i, i));
            next += 1;
        }
    }
    if next != end {
        return None;
    }
    for (i, &(id, n)) in rows.iter().enumerate().rev() {
        if next > first && n == next - 1 && eligible(id, n) {
            bounds.get_mut(&n)?.1 = i;
            next -= 1;
        }
    }
    if next != first {
        return None;
    }
    if bounds.values().all(|(lo, hi)| lo == hi) {
        return Some(Trace::Unique(bounds.values().map(|&(i, _)| rows[i].0).collect()));
    }
    // An eligible occurrence between the extremal positions can use
    // the earliest prefix and latest suffix. Outside that interval no
    // embedding exists. Never classify by membership in just two traces.
    Some(Trace::Ambiguous(rows.iter().enumerate().map(|(i, &(id, n))| {
        let used = match bounds.get(&n) {
            Some(&(lo, hi)) if eligible(id, n) && (lo..=hi).contains(&i) => (lo == hi).then_some(true),
            _ => Some(false),
        };
        (id, used)
    }).collect()))
}

// An indexed full refund can only remove a candidate that was undecided
// after applying positive order evidence. It never selects a sibling by
// nonce. Recompute the entire serial interval including all remaining ties.
pub(in crate::market_action) fn excluding(
    rows: &[(Hash64, u64)], first: u64, end: u64, required: &BTreeMap<u64, Hash64>, excluded: &BTreeSet<Hash64>,
) -> Option<Trace> {
    let Trace::Ambiguous(before) = consumed(rows, first, end, required)? else { return None };
    if excluded.is_empty() || excluded.iter().any(|id| before.get(id) != Some(&None)) {
        return None;
    }
    let remaining: Vec<_> = rows.iter().copied().filter(|(id, _)| !excluded.contains(id)).collect();
    let mut trace = consumed(&remaining, first, end, required)?;
    if let Trace::Ambiguous(states) = &mut trace {
        states.extend(excluded.iter().map(|&id| (id, Some(false))));
    }
    Some(trace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refund_exclusions_recompute_the_whole_sequence_and_leave_unrelated_ties() {
        let h = Hash64::from_u64_word;
        let rows = [(h(1), 7), (h(2), 8), (h(3), 7), (h(4), 8), (h(5), 9), (h(6), 9)];
        let run = |ids: &[u64]| excluding(&rows, 7, 10, &BTreeMap::new(), &ids.iter().copied().map(h).collect());
        let Some(Trace::Ambiguous(status)) = run(&[1]) else { panic!() };
        assert_eq!(status[&h(1)], Some(false));
        assert_eq!(status[&h(2)], Some(false));
        assert_eq!(status[&h(3)], Some(true));
        assert_eq!(status[&h(4)], Some(true));
        assert_eq!(status[&h(5)], None);
        assert_eq!(status[&h(6)], None);
        assert!(run(&[1, 4]).is_none());
        assert!(run(&[42]).is_none());
        let pinned = BTreeMap::from([(7, h(1))]);
        for id in [1, 3] {
            assert!(excluding(&rows, 7, 10, &pinned, &BTreeSet::from([h(id)])).is_none());
        }
    }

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
                            Some(Trace::Ambiguous(uses)) => {
                                assert!(valid.len() > 1);
                                for (id, _) in &rows {
                                    let count = valid.iter().filter(|set| set.contains(id)).count();
                                    assert_eq!(uses[id], (count == 0 || count == valid.len()).then_some(count > 0));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_middle_candidate_remains_possible_at_the_maximum_counter() {
        let h = Hash64::from_u64_word;
        let n = u64::MAX - 1;
        let rows: Vec<_> = (1..=MAX_TRANSFERS as u64).map(|i| (h(i), n)).collect();
        let Some(Trace::Ambiguous(status)) = consumed(&rows, n, u64::MAX, &BTreeMap::new()) else { panic!() };
        assert_eq!(status.len(), MAX_TRANSFERS);
        assert!(status.values().all(Option::is_none));
        let fixed = BTreeMap::from([(n, h(12))]);
        assert!(matches!(consumed(&rows, n, u64::MAX, &fixed), Some(Trace::Unique(ids)) if ids == BTreeSet::from([h(12)])));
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
