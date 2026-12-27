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
    before: Option<Rank>,
}

pub(super) struct Page {
    start: Cursor,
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
    /// Each key that misses or leaves the fresh prefix reaches the
    /// rotation heap exactly once. The first page and all uncrowded
    /// passes return the original newest-first selection.
    pub(super) fn scan(cursor: &Mutex<Cursor>, eligible: impl Iterator<Item = Rank>) -> Self {
        let start = *cursor.lock();
        let mut fresh = BinaryHeap::with_capacity(FRESH);
        let mut rotating = BinaryHeap::with_capacity(ROTATING);
        let mut crowded = false;
        for key in eligible {
            let Some(other) = retain(&mut fresh, FRESH, key) else { continue };
            // Prefer the next strictly older ranks. Fill a short page
            // with the newest remainder, including when the cursor left
            // the set. No second walk of the tip store is necessary.
            let older = start.before.is_none_or(|cut| other < cut);
            crowded |= retain(&mut rotating, ROTATING, (older, other)).is_some();
        }
        let mut keys = Vec::with_capacity(fresh.len() + rotating.len());
        keys.extend(fresh.into_iter().map(|Reverse(key)| key));
        keys.extend(rotating.into_iter().map(|Reverse((_, key))| key));
        keys.sort_unstable_by(|a, b| b.cmp(a));
        Self { start, keys, crowded }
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
            // The wrapped (newer) portion is visited first after restoring
            // ordinary priority. In cursor order it belongs at the end.
            let wrapped = tail.partition_point(|&key| self.start.before.is_some_and(|cut| key >= cut));
            if seen == tail.len() && wrapped > 0 {
                Some(tail[wrapped - 1])
            } else if seen <= wrapped && wrapped < tail.len() {
                return; // The first older rank is still unvisited.
            } else {
                Some(tail[seen - 1])
            }
        } else {
            None
        };
        let mut shared = cursor.lock();
        if *shared == self.start {
            // Concurrent scans of the same page move the cursor once.
            // Revision also distinguishes a full cycle back to the same key.
            *shared = Cursor { revision: self.start.revision.wrapping_add(1), before };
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
    fn stable_frontier_matches_sorted_reference_even_with_equal_times() {
        for count in 0..=3 * WIDTH as u8 + 1 {
            let cursor = Mutex::new(Cursor::default());
            let mut reference = (1..=count).rev().map(|n| (7, key(n).1)).collect::<Vec<_>>();
            reference.sort_unstable_by(|a, b| b.cmp(a));
            let split = FRESH.min(reference.len());
            for _ in 0..=WIDTH {
                // Interleave the two parity classes differently from rank order.
                let order = reference.iter().step_by(2).chain(reference.iter().skip(1).step_by(2));
                let page = Page::scan(&cursor, order.copied());
                let mut expected = reference.iter().copied().take(WIDTH).collect::<Vec<_>>();
                expected.sort_unstable_by(|a, b| b.cmp(a));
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
            assert!(page.keys.windows(2).all(|pair| pair[0] > pair[1]));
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
        assert_eq!(&wrapped.keys[WIDTH - 2..], &[key(2), key(1)]);
        wrapped.finish(&cursor, 2);
        assert_eq!(cursor.lock().before, Some(key(3)));
        wrapped.finish(&cursor, 1);
        assert_eq!(cursor.lock().before, Some(key(2)));
        let last = scan(&cursor, count);
        assert_eq!(last.keys[WIDTH - 1], key(1));
        last.finish(&cursor, 0);
        assert_eq!(cursor.lock().before, Some(last.keys[WIDTH - 2]));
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
