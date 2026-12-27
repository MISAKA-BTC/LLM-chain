//! Local, serial scheduling only. Neither membership nor a cooldown
//! authorizes a fetch. The caller checks the selected state on each turn.
use super::Query;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const CURRENT: usize = 12;
const RETAINED: usize = 24;
const SPACING: Duration = Duration::from_millis(250);
const RETRY: Duration = Duration::from_secs(5);
const LIFETIME: Duration = Duration::from_secs(30);

struct Demand {
    query: Query,
    current: Option<Instant>,
    retained: Option<Instant>,
}

#[derive(Default)]
pub(in crate::palw_tb1_holder::successor_exchange) struct Turns {
    import: Option<u64>,
    queue: VecDeque<Demand>,
    prefer_retained: bool,
    ordinary_due: u8,
    after: Option<Instant>,
    // A query may disappear from the current snapshot before its first
    // retained observation. Cooldowns alone can never generate demand.
    // At most 30s / 250ms entries, including the pending serial lookup.
    cooldowns: VecDeque<(Query, Instant)>,
    pending: Option<Query>,
}

impl Turns {
    fn expire(&mut self, import: u64, now: Instant) {
        if self.import != Some(import) {
            *self = Self { import: Some(import), ..Self::default() };
        }
        self.cooldowns.retain(|&(_, until)| now < until);
        self.queue.retain_mut(|row| {
            row.current = row.current.filter(|&until| now < until);
            row.retained = row.retained.filter(|&until| now < until);
            row.current.is_some() || row.retained.is_some()
        });
    }

    fn cooling(&self, query: Query) -> bool {
        self.cooldowns.iter().any(|(item, _)| *item == query)
    }

    fn retain_query(&mut self, query: Query, until: Instant) {
        if let Some(row) = self.queue.iter_mut().find(|row| row.query == query && row.retained.is_some()) {
            row.retained = Some(until);
            return;
        }
        if self.queue.iter().filter(|row| row.retained.is_some()).count() == RETAINED {
            // Repeated subsets may total more than 24. Make room only by
            // replacing a serviced, cooling lease, never one waiting its turn.
            if self.cooling(query) {
                return;
            }
            let Some(index) = self.queue.iter().position(|row| row.retained.is_some() && self.cooling(row.query)) else {
                return;
            };
            if self.queue[index].current.is_some() {
                self.queue[index].retained = None;
            } else {
                self.queue.remove(index);
            }
        }
        if let Some(row) = self.queue.iter_mut().find(|row| row.query == query) {
            row.retained = Some(until);
        } else {
            self.queue.push_back(Demand { query, current: None, retained: Some(until) });
        }
    }

    pub(super) fn observe(&mut self, import: u64, retained: bool, queries: impl IntoIterator<Item = Query>, now: Instant) {
        self.expire(import, now);
        let until = now + LIFETIME;
        if retained {
            for query in queries {
                self.retain_query(query, until);
            }
        } else {
            // Current is a complete snapshot. Keep survivors in their
            // existing FIFO positions, including any that also have leases.
            let mut snapshot = Vec::with_capacity(CURRENT);
            for query in queries {
                if !snapshot.contains(&query) {
                    snapshot.push(query);
                }
                if snapshot.len() == CURRENT {
                    break;
                }
            }
            self.queue.retain_mut(|row| {
                row.current = snapshot.contains(&row.query).then_some(until);
                row.current.is_some() || row.retained.is_some()
            });
            for query in snapshot {
                if !self.queue.iter().any(|row| row.query == query) {
                    self.queue.push_back(Demand { query, current: Some(until), retained: None });
                }
            }
        }
    }

    // When all classes are saturated, leave at least three of every four
    // reads to the existing current/retained rotation. Share its spacing.
    pub(super) fn allow_incoming(&mut self, import: u64, now: Instant) -> bool {
        self.expire(import, now);
        !self.after.is_some_and(|after| now < after)
            && (self.ordinary_due == 0 || !self.queue.iter().any(|row| !self.cooling(row.query)))
    }

    pub(super) fn next_with_incoming(&mut self, import: u64, now: Instant, incoming: Option<Query>) -> Option<Query> {
        if let Some(query) = incoming
            && self.allow_incoming(import, now)
            && !self.cooling(query)
        {
            self.ordinary_due = 3;
            return Some(self.start(query, now));
        }
        self.next(import, now)
    }

    pub(super) fn next(&mut self, import: u64, now: Instant) -> Option<Query> {
        self.expire(import, now);
        if self.after.is_some_and(|after| now < after) {
            return None;
        }
        let index = [self.prefer_retained, !self.prefer_retained]
            .into_iter()
            .find_map(|retained| self.queue.iter().position(|row| row.current.is_none() == retained && !self.cooling(row.query)))?;
        let row = self.queue.remove(index)?;
        self.prefer_retained = row.current.is_some();
        let query = row.query;
        self.queue.push_back(row);
        self.ordinary_due = self.ordinary_due.saturating_sub(1);
        Some(self.start(query, now))
    }

    fn start(&mut self, query: Query, now: Instant) -> Query {
        self.after = Some(now + SPACING);
        // Arm the retry before returning so even an early error is paced.
        self.cooldowns.push_back((query, now + RETRY));
        self.pending = Some(query);
        query
    }

    // Synchronous caller: finish the most recent turn before starting another.
    pub(super) fn finish(&mut self, query: Query, present: bool, now: Instant) {
        if self.pending != Some(query) {
            return;
        }
        self.pending = None;
        self.after = Some(now + SPACING);
        if let Some((_, until)) = self.cooldowns.back_mut().filter(|(q, _)| *q == query) {
            *until = now + if present { LIFETIME } else { RETRY };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::Hash64;

    fn key(id: u64) -> Query {
        Query {
            assignment: Hash64::from_u64_word(1),
            seat: 1,
            purpose: 2,
            block: Hash64::from_u64_word(2),
            commitment: Hash64::from_u64_word(id),
        }
    }

    #[test]
    fn successor_shares_spacing_and_cannot_displace_current_or_retained_work() {
        let start = Instant::now();
        let mut turns = Turns::default();
        turns.observe(1, false, [1, 2, 3].map(key), start);
        turns.observe(1, true, [4, 5, 6].map(key), start);
        for (step, expected) in [7, 1, 4, 2, 8, 5, 3, 6].into_iter().enumerate() {
            let now = start + SPACING * step as u32;
            let candidate = Some(key(if step == 0 { 7 } else { 8 }));
            assert_eq!(turns.next_with_incoming(1, now, candidate), Some(key(expected)));
            turns.finish(key(expected), true, now);
            assert_eq!(turns.next_with_incoming(1, now, Some(key(9))), None);
        }
        assert!(turns.allow_incoming(1, start + SPACING * 8));
        assert_eq!(turns.next_with_incoming(1, start + SPACING * 8, Some(key(7))), None);
        assert_eq!(turns.next_with_incoming(2, start + SPACING * 8, Some(key(7))), Some(key(7)));
    }

    #[test]
    fn alternating_classes_keep_fifo_despite_reordering_and_replacement() {
        let mut turns = Turns::default();
        let start = Instant::now();
        turns.observe(1, false, [1, 2, 3].map(key), start);
        turns.observe(1, true, [1, 4, 5].map(key), start);
        for (i, id) in [1, 4, 2, 5, 3, 6].into_iter().enumerate() {
            let now = start + SPACING * i as u32;
            if i > 0 {
                turns.observe(1, false, [6, 3, 2, 6].map(key), now);
                turns.observe(1, true, [5, 4].map(key), now);
            }
            assert_eq!(turns.next(1, now), Some(key(id)));
            turns.finish(key(id), false, now);
            assert_eq!(turns.next(1, now + Duration::from_millis(249)), None);
        }
    }

    #[test]
    fn missing_completion_failure_and_hit_survive_snapshot_churn() {
        let mut turns = Turns::default();
        let start = Instant::now();
        for (id, completion, wait) in [(1, None, RETRY), (2, Some(false), RETRY), (3, Some(true), LIFETIME)] {
            turns.observe(id, false, [key(id)], start);
            assert_eq!(turns.next(id, start), Some(key(id)));
            if let Some(hit) = completion {
                turns.finish(key(id), hit, start);
            }
            turns.observe(id, false, [], start + SPACING);
            turns.observe(id, true, [key(id)], start + SPACING);
            let before = start + wait - Duration::from_millis(1);
            turns.observe(id, true, [key(id), key(id)], before);
            assert_eq!(turns.next(id, before), None);
            assert_eq!(turns.next(id, start + wait), Some(key(id)));
        }
    }

    #[test]
    fn leases_age_independently_and_import_discards_old_demand() {
        let mut turns = Turns::default();
        let start = Instant::now();
        turns.observe(1, true, [1, 2].map(key), start);
        turns.observe(1, false, [3].map(key), start);
        turns.observe(1, true, [2].map(key), start + SPACING);
        let now = start + LIFETIME;
        assert_eq!(turns.next(1, now), Some(key(2)));
        assert_eq!(turns.queue.len(), 1);
        assert_eq!(turns.next(2, now), None);
        turns.observe(2, false, [key(2)], now);
        turns.finish(key(2), true, now);
        assert_eq!(turns.next(2, now), Some(key(2)));
    }

    #[test]
    fn repeated_overflow_reaches_even_the_last_retained_key() {
        let mut turns = Turns::default();
        let start = Instant::now();
        let mut seen = Vec::new();
        for i in 0..42 {
            let now = start + SPACING * i;
            turns.observe(1, false, (1..=15).map(key), now);
            turns.observe(1, true, (21..=50).map(key), now);
            assert_eq!(turns.queue.len(), 36);
            let query = turns.next(1, now).unwrap();
            assert!(!seen.contains(&query));
            seen.push(query);
            turns.finish(query, true, now);
        }
        assert!((1..=12).chain(21..=50).all(|id| seen.contains(&key(id))));
    }
}
