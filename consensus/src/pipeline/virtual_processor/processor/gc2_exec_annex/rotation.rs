//! A producer preference only. Keep a fresh prefix and page through the
//! remaining timestamp/hash ranks. Neither identifiers nor earlier verdicts
//! can authorize a trial: each call builds its own eligible stream anew.
use super::BlockHash;
use parking_lot::Mutex;
use std::{cmp::Reverse, collections::BinaryHeap};

pub(super) const WIDTH: usize = 4 * kaspa_consensus_core::palw_exec_v2_anchor::PALW_EXEC_V2_MAX_HEADS;
const FRESH: usize = WIDTH / 2;
const ROTATING: usize = WIDTH - FRESH;
type Rank = (u64, BlockHash);

/// One per processor. The boundary is only an ordering hint, even when
/// the parent or the virtual publication changes. Never skip a live tip
/// just because it is on the other side of an old boundary.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cursor {
    revision: u64,
    parent: Option<BlockHash>,
    before: Option<Rank>,
    // An empty or short pass on a competing parent must not repeatedly
    // reset the longer queue when the original parent becomes live again.
    previous: Option<(BlockHash, Option<Rank>)>,
}

impl Cursor {
    fn boundary(self, parent: BlockHash) -> Option<Rank> {
        match self.previous {
            Some((saved, before)) if saved == parent => before,
            // Preserve rolling progress on a continuously advancing chain.
            _ => self.before,
        }
    }

    fn advance(self, parent: BlockHash, before: Option<Rank>) -> Self {
        let previous = if self.parent == Some(parent) {
            self.previous
        } else {
            self.parent.map(|old| (old, self.before))
        };
        Self { revision: self.revision.wrapping_add(1), parent: Some(parent), before, previous }
    }
}

pub(super) struct Page {
    start: Cursor,
    parent: BlockHash,
    keys: Vec<Rank>,
    crowded: bool,
}

/// Return the displaced candidate, if any, without growing the heap.
fn retain<T: Ord>(heap: &mut BinaryHeap<Reverse<T>>, limit: usize, mut item: T) -> Option<T> {
    if heap.len() < limit {
        heap.push(Reverse(item));
        return None;
    }
    if let Some(mut floor) = heap.peek_mut() {
        if item > floor.0 {
            std::mem::swap(&mut item, &mut floor.0);
        }
    }
    Some(item)
}

impl Page {
    #[cfg(test)]
    pub(super) fn scan(cursor: &Mutex<Cursor>, eligible: impl Iterator<Item = Rank>) -> Self {
        let start = *cursor.lock();
        Self::for_parent(start, BlockHash::default(), eligible)
    }

    /// Each key that misses or leaves the fresh prefix reaches the
    /// rotation heap exactly once. The first page and all uncrowded
    /// passes return the original newest-first selection.
    pub(super) fn for_parent(start: Cursor, parent: BlockHash, eligible: impl Iterator<Item = Rank>) -> Self {
        let before = start.boundary(parent);
        let mut fresh = BinaryHeap::with_capacity(FRESH);
        let mut rotating = BinaryHeap::with_capacity(ROTATING);
        let mut crowded = false;
        for key in eligible {
            let Some(other) = retain(&mut fresh, FRESH, key) else { continue };
            // Prefer the next strictly older ranks. Fill a short page
            // with the newest remainder, including when the cursor left
            // the set. No second walk of the tip store is necessary.
            let older = before.is_none_or(|cut| other < cut);
            crowded |= retain(&mut rotating, ROTATING, (older, other)).is_some();
        }
        let mut keys = Vec::with_capacity(fresh.len() + rotating.len());
        keys.extend(fresh.into_iter().map(|Reverse(key)| key));
        keys.extend(rotating.into_iter().map(|Reverse((_, key))| key));
        keys.sort_unstable_by(|a, b| b.cmp(a));
        if crowded && let Some(cut) = before {
            // Keep the fresh prefix first. On a short final stretch of the
            // rotation, try its older ranks before wrapping to newer ranks.
            // Otherwise a repeated success in the wrapped portion can fill
            // the last slot before we ever inspect the oldest live tip.
            let tail = &mut keys[FRESH..];
            let wrapped = tail.partition_point(|&key| key >= cut);
            tail.rotate_left(wrapped);
        }
        Self { start, parent, keys, crowded }
    }

    pub(super) fn tips(&self) -> impl ExactSizeIterator<Item = BlockHash> + '_ {
        self.keys.iter().map(|&(_, id)| id)
    }

    /// Count all inspected tips, including failed decodes and rejected
    /// trials. If the producer filled up part-way through the page, don't
    /// advance past a rank it never reached.
    pub(super) fn finish(&self, cursor: &Mutex<Cursor>, remaining: usize) {
        let before = if self.crowded {
            let tail = &self.keys[FRESH..];
            let Some(seen) = tail.len().checked_sub(remaining).filter(|n| *n > 0) else { return };
            // The tail is already in traversal order, even across wrap.
            Some(tail[seen - 1])
        } else {
            None
        };
        let mut shared = cursor.lock();
        if *shared == self.start {
            // Concurrent scans of the same page move the cursor once.
            // Revision also distinguishes a full cycle back to the same key.
            *shared = self.start.advance(self.parent, before);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn key(n: u8) -> Rank {
        (u64::from(n / 5), BlockHash::from_bytes([n; 64]))
    }

    fn scan(cursor: &Mutex<Cursor>, count: u8) -> Page {
        Page::scan(cursor, (1..=count).map(key))
    }

    #[test]
    fn stable_frontier_matches_circular_reference_even_with_equal_times() {
        for count in 0..=3 * WIDTH as u8 + 1 {
            let cursor = Mutex::new(Cursor::default());
            let mut reference = (1..=count).rev().map(|n| (7, key(n).1)).collect::<Vec<_>>();
            reference.sort_unstable_by(|a, b| b.cmp(a));
            let split = FRESH.min(reference.len());
            for _ in 0..=WIDTH {
                // Interleave the two parity classes differently from rank order.
                let order = reference.iter().step_by(2).chain(reference.iter().skip(1).step_by(2));
                let page = Page::scan(&cursor, order.copied());
                let expected = reference.iter().copied().take(WIDTH).collect::<Vec<_>>();
                assert_eq!(page.keys, expected);
                page.finish(&cursor, 0);
                if reference.len() > WIDTH {
                    reference[split..].rotate_left(ROTATING);
                }
            }
        }
    }

    #[test]
    fn same_branch_invalid_prefix_cannot_hide_an_older_live_tip() {
        let cursor = Mutex::new(Cursor::default());
        let count = (3 * WIDTH + 1) as u8;
        let passes = (count as usize - FRESH).div_ceil(ROTATING);
        let mut covered = BTreeSet::new();
        for turn in 0..passes {
            let page = scan(&cursor, count);
            assert_eq!(page.keys.len(), WIDTH);
            assert_eq!(page.keys.iter().collect::<BTreeSet<_>>().len(), WIDTH);
            assert!(page.keys[FRESH..].windows(2).filter(|pair| pair[0] < pair[1]).count() <= 1);
            assert!(page.keys.iter().take(FRESH).copied().eq((1..=count).rev().take(FRESH).map(key)));
            let mut candidates = page.tips();
            // Simulate all newer candidates failing a decode or an exact trial.
            let mut usable = false;
            let decoded = candidates.by_ref().filter_map(|hash| {
                covered.insert(hash);
                (hash.as_bytes()[0] % 2 != 0).then_some((hash, None))
            });
            super::super::exec_tip_selection::prioritize(decoded, 1, |hash| {
                usable = hash == key(1).1;
                usable
            });
            assert_eq!(usable, turn + 1 == passes);
            page.finish(&cursor, candidates.len());
        }
        assert_eq!(covered.len(), count as usize);
    }

    #[test]
    fn a_partial_success_moves_only_past_visited_ranks() {
        let cursor = Mutex::new(Cursor::default());
        let count = (2 * WIDTH) as u8;
        let first = scan(&cursor, count);
        first.finish(&cursor, WIDTH - 1);
        assert!(cursor.lock().before.is_none());
        first.finish(&cursor, ROTATING - 2);
        let second = scan(&cursor, count);
        assert_eq!(second.keys[FRESH], first.keys[FRESH + 2]);
        assert_eq!(&second.keys[..FRESH], &first.keys[..FRESH]);
        second.finish(&cursor, 0);
        assert_eq!(cursor.lock().before, second.keys.last().copied());
    }

    #[test]
    fn wrapped_page_preserves_unvisited_older_ranks_and_resumes_after_wrap() {
        let cursor = Mutex::new(Cursor::default());
        let count = (WIDTH + 2) as u8;
        scan(&cursor, count).finish(&cursor, 0);
        let wrapped = scan(&cursor, count);
        assert_eq!(&wrapped.keys[FRESH..FRESH + 2], &[key(2), key(1)]);
        wrapped.finish(&cursor, ROTATING);
        assert_eq!(cursor.lock().before, Some(key(3)));
        wrapped.finish(&cursor, ROTATING - 1);
        assert_eq!(cursor.lock().before, Some(key(2)));
        let last = scan(&cursor, count);
        assert_eq!(last.keys[FRESH], key(1));
        last.finish(&cursor, 0);
        assert_eq!(cursor.lock().before, last.keys.last().copied());
    }

    #[test]
    fn one_remaining_slot_per_attempt_reaches_the_entire_tail_before_repeating() {
        let cursor = Mutex::new(Cursor::default());
        let count = (WIDTH + 2) as u8;
        let newest_rotating = count - FRESH as u8;
        // No fresh tip is eligible. Every rotating tip would fill the
        // remaining slot. Nothing is committed by a template attempt.
        for expected in (1..=newest_rotating).rev().chain([newest_rotating]) {
            let page = scan(&cursor, count);
            let mut tips = page.tips();
            let mut accepted = None;
            super::super::exec_tip_selection::prioritize(tips.by_ref().map(|id| (id, None)), 1, |id| {
                if id.as_bytes()[0] > newest_rotating {
                    return false;
                }
                accepted = Some(id);
                true
            });
            assert_eq!(accepted, Some(key(expected).1));
            assert_eq!(tips.len(), ROTATING - 1);
            page.finish(&cursor, tips.len());
            assert_eq!(cursor.lock().before, Some(key(expected)));
        }
    }

    #[test]
    fn removing_the_boundary_still_visits_older_ties_before_wrapping() {
        let cursor = Mutex::new(Cursor::default());
        let count = (WIDTH + 2) as u8;
        let tied = |n| (5, key(n).1);
        let first = Page::scan(&cursor, (1..=count).map(tied));
        first.finish(&cursor, 0);
        assert_eq!(cursor.lock().before, Some(tied(3)));
        let changed = Page::scan(&cursor, (1..=count).rev().filter(|&n| n != 3).map(tied));
        assert_eq!(&changed.keys[FRESH..FRESH + 3], &[tied(2), tied(1), tied(count - FRESH as u8)]);
        changed.finish(&cursor, ROTATING - 3);
        assert_eq!(cursor.lock().before, Some(tied(count - FRESH as u8)));
        // Once the frontier fits on one page, ordinary newest-first wins.
        let small = Page::scan(&cursor, (1..=WIDTH as u8).map(tied));
        assert!(small.keys.iter().copied().eq((1..=WIDTH as u8).rev().map(tied)));
    }

    #[test]
    fn cursor_is_not_an_eligibility_cache_or_a_source_of_old_hashes() {
        let cursor = Mutex::new(Cursor::default());
        let count = (2 * WIDTH) as u8;
        scan(&cursor, count).finish(&cursor, 0);
        let mut reads = 0;
        let replacement = Page::scan(
            &cursor,
            (1..=count).rev().filter_map(|n| {
                reads += 1;
                (n % 2 == 0).then_some(key(n))
            }),
        );
        assert_eq!(reads, count);
        assert!(replacement.keys.iter().copied().eq((1..=count).rev().step_by(2).map(key)));
        replacement.finish(&cursor, 0);
        assert_eq!(cursor.lock().before, None);
        let restored = scan(&cursor, count);
        assert!(restored.keys.iter().copied().eq((1..=count).rev().take(WIDTH).map(key)));
    }

    #[test]
    fn alternating_an_empty_parent_does_not_hide_the_oldest_usable_attachment() {
        let cursor = Mutex::new(Cursor::default());
        let (a, b) = (key(201).1, key(202).1);
        let count = (2 * WIDTH + 1) as u8;
        let passes = (count as usize - FRESH).div_ceil(ROTATING);
        for turn in 1..=passes {
            let page = Page::for_parent(*cursor.lock(), a, (1..=count).map(key));
            let mut tips = page.tips();
            let mut chosen = None;
            super::super::exec_tip_selection::prioritize(tips.by_ref().map(|id| (id, None)), 1, |id| {
                if id != key(1).1 { return false; }
                chosen = Some(id);
                true
            });
            assert_eq!(chosen, (turn == passes).then_some(key(1).1));
            page.finish(&cursor, tips.len());

            // Both an empty pass and a short pass on B reset only B.
            for size in [0, 7] {
                let other = Page::for_parent(*cursor.lock(), b, (1..=size).map(key));
                assert_eq!(other.keys, (1..=size).rev().map(key).collect::<Vec<_>>());
                other.finish(&cursor, 0);
            }
        }
    }

    #[test]
    fn returning_parent_rechecks_its_live_set_and_preserves_unvisited_wrapped_ranks() {
        let cursor = Mutex::new(Cursor::default());
        let (a, b) = (key(201).1, key(202).1);
        let count = (WIDTH + 2) as u8;
        let first = Page::for_parent(*cursor.lock(), a, (1..=count).map(key));
        first.finish(&cursor, 0);
        let other = Page::for_parent(*cursor.lock(), b, std::iter::empty());
        other.finish(&cursor, 0);
        let wrapped = Page::for_parent(*cursor.lock(), a, (1..=count).map(key));
        assert_eq!(&wrapped.keys[FRESH..FRESH + 2], &[key(2), key(1)]);
        wrapped.finish(&cursor, ROTATING);
        assert_eq!(cursor.lock().boundary(a), Some(key(3)));
        wrapped.finish(&cursor, ROTATING - 1);
        assert_eq!(cursor.lock().boundary(a), Some(key(2)));
        let replaced = Page::for_parent(*cursor.lock(), a, (2..=count).map(key));
        assert!(!replaced.keys.contains(&key(1)));
        assert_eq!(replaced.keys.len(), WIDTH);
    }

    #[test]
    fn new_parents_keep_rolling_and_delayed_completion_cannot_rewrite_either_position() {
        let cursor = Mutex::new(Cursor::default());
        let (a, b, c) = (key(201).1, key(202).1, key(203).1);
        let count = (3 * WIDTH) as u8;
        let page = |parent| Page::for_parent(*cursor.lock(), parent, (1..=count).map(key));
        page(a).finish(&cursor, 0);
        let slow = page(a);
        let other = page(b);
        assert_eq!(slow.keys, other.keys);
        other.finish(&cursor, 0);
        let snapshot = *cursor.lock();
        slow.finish(&cursor, ROTATING - 1);
        assert!(*cursor.lock() == snapshot);
        assert_eq!(page(a).keys, slow.keys);
        let fresh = page(c);
        assert_eq!(fresh.keys, page(b).keys);
        assert_ne!(fresh.keys, slow.keys);
        fresh.finish(&cursor, 0);
        assert_eq!(cursor.lock().previous, Some((b, snapshot.before)));
    }

    #[test]
    fn late_concurrent_call_cannot_rewind_or_skip_a_page_even_after_reset() {
        let cursor = Mutex::new(Cursor::default());
        let count = (2 * WIDTH) as u8;
        let delayed = scan(&cursor, count);
        let concurrent = Page::scan(&cursor, (1..=count).rev().map(key));
        assert_eq!(delayed.keys, concurrent.keys);
        concurrent.finish(&cursor, 0);
        let second = scan(&cursor, count);
        second.finish(&cursor, 0);
        delayed.finish(&cursor, 0);
        assert_eq!(cursor.lock().before, second.keys.last().copied());
        scan(&cursor, 0).finish(&cursor, 0);
        delayed.finish(&cursor, 0);
        assert_eq!(cursor.lock().before, None);
        assert_eq!(scan(&Mutex::new(Cursor::default()), count).keys, delayed.keys);
    }
}
