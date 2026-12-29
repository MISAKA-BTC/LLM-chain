//! Per-read reuse of already checked SecurityParent history. The enclosing
//! Gc2Walks is scoped to one processor, profile, import and pruning view.
//! Score also owns the exact credit index root. No entry is persistent.
use super::*;

enum Offset {
    Candidate(Option<Uint512>),
    Ancestor { from: BlockHash, before: Uint512 },
}

struct Entry {
    offset: Offset,
    _lease: Option<NativeDemandLeaseV1>,
}

#[derive(Default)]
struct CheckedSums {
    rows: BTreeMap<BlockHash, Entry>,
    limit: usize,
}

impl CheckedSums {
    // Each entry is inserted only after the ordinary parent reader and
    // cycle checks succeed. Never interpret a partially walked lane as a
    // completed suffix, even after a retry from a resource interruption.
    fn record(&mut self, lane: Candidate) {
        if self.rows.len() >= self.limit || self.rows.contains_key(&lane.at) {
            return;
        }
        let offset = if lane.at == lane.anchor {
            Offset::Candidate(None)
        } else if matches!(self.rows.get(&lane.anchor).map(|r| &r.offset), Some(Offset::Candidate(None))) {
            Offset::Ancestor { from: lane.anchor, before: lane.score }
        } else {
            return;
        };
        let size = btree_node_envelope_bytes_v1::<BlockHash, Entry>();
        let Ok(lease) = reserve_native_pending_requests_v1(size as u64) else {
            // Optional acceleration must not crowd out the normal reader.
            self.rows.clear();
            self.limit = 0;
            return;
        };
        let entry = self.rows.entry(lane.at).or_insert(Entry { offset, _lease: lease });
        if let Some(owner) = &entry._lease {
            owner.materialized_v1();
        }
    }

    fn commit(&mut self, anchor: BlockHash, sum: Uint512) {
        if let Some(Entry { offset: Offset::Candidate(total), .. }) = self.rows.get_mut(&anchor) {
            if total.is_none() {
                *total = Some(sum);
            }
        }
    }

    fn suffix(&self, at: BlockHash) -> io::Result<Option<Uint512>> {
        let Some(row) = self.rows.get(&at) else { return Ok(None) };
        match &row.offset {
            Offset::Candidate(total) => Ok(*total),
            Offset::Ancestor { from, before } => {
                let Some(Entry { offset: Offset::Candidate(Some(total)), .. }) = self.rows.get(from) else { return Ok(None) };
                // 'before' excludes the junction. Its weight belongs to the
                // suffix exactly once, including when at is itself a candidate.
                let (sum, underflow) = total.overflowing_sub(*before);
                if underflow {
                    return Err(invalid("GC2 history score underflow"));
                }
                Ok(Some(sum))
            }
        }
    }
}

pub(super) struct Score {
    pub(super) root: Hash64,
    after: Option<BlockHash>,
    current: Option<Candidate>,
    best: SecurityAnchorOrder,
    confirmed: BlockHash,
    sums: CheckedSums,
    replay_best: bool,
    replaying: bool,
    done: bool,
}

fn start(anchor: BlockHash) -> Candidate {
    Candidate { anchor, at: anchor, cycle: Cycle::new(anchor), score: Uint512::ZERO, depth: 0, confirmed: None }
}

impl Score {
    pub(super) fn new(root: Hash64, bootstrap: BlockHash, initial: Uint512, limit: u32) -> Self {
        Self {
            root,
            after: None,
            current: None,
            best: SecurityAnchorOrder { anchor: bootstrap, score: initial },
            confirmed: bootstrap,
            sums: CheckedSums { rows: BTreeMap::new(), limit: limit as usize },
            replay_best: false,
            replaying: false,
            done: false,
        }
    }

    pub(super) fn result(&self) -> Option<(BlockHash, BlockHash)> {
        self.done.then_some((self.best.anchor, self.confirmed))
    }

    /// One existing slice unit. A hit consumes a unit even when no
    /// physical parent lookup is needed. Confirmation is never memoized.
    pub(super) fn step(
        &mut self,
        bootstrap: BlockHash,
        genesis: BlockHash,
        next: impl FnOnce(Option<BlockHash>) -> Option<BlockHash>,
        own: impl FnOnce(BlockHash) -> Uint512,
        advance: impl FnOnce(Candidate, Uint512) -> io::Result<Candidate>,
    ) -> io::Result<()> {
        if self.done {
            return Ok(());
        }
        if self.current.is_none() {
            if let Some(anchor) = next(self.after) {
                self.after = Some(anchor);
                if anchor == bootstrap {
                    return Ok(());
                }
                self.current = Some(start(anchor));
            } else {
                self.sums.rows.clear();
                if !self.replay_best {
                    self.done = true;
                    return Ok(());
                }
                self.replaying = true;
                self.current = Some(start(self.best.anchor));
            }
        }
        let lane = self.current.expect("active walk");
        let weight = own(lane.at);
        let suffix = if lane.at == bootstrap {
            Some(weight)
        } else if lane.at == genesis {
            return Err(invalid("GC2 credit history ended before the adopted bootstrap"));
        } else if !self.replaying && weight != Uint512::ZERO {
            self.sums.suffix(lane.at)?
        } else {
            None
        };
        if let Some(tail) = suffix {
            let (sum, overflow) = lane.score.overflowing_add(tail);
            if overflow {
                return Err(invalid("GC2 credit score overflow"));
            }
            let order = SecurityAnchorOrder { anchor: lane.anchor, score: sum };
            if self.replaying {
                if order != self.best {
                    return Err(invalid("GC2 winning history changed during replay"));
                }
                self.confirmed = lane.confirmed.unwrap_or(bootstrap);
                self.done = true;
            } else {
                self.sums.commit(lane.anchor, sum);
                if order.compare(&self.best).is_gt() {
                    self.best = order;
                    self.replay_best = lane.at != bootstrap;
                    self.confirmed = lane.confirmed.unwrap_or(bootstrap);
                }
            }
            self.current = None;
        } else {
            let parent = advance(lane, weight).map_err(|err| {
                // The next call may need memory currently used by optional
                // acceleration. Keep only the checked lane position.
                self.sums.rows.clear();
                self.sums.limit = 0;
                err
            })?;
            if !self.replaying && weight != Uint512::ZERO {
                self.sums.record(lane);
            }
            self.current = Some(parent);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> BlockHash {
        BlockHash::from_u64_word(10 + n)
    }

    #[test]
    fn restarted_parallel_finals_count_one_anchor_and_keep_branch_local_depth() {
        // 1 <- 2 <- 3 and 1 <- 4, 2 carries three units from distinct
        // Finals. Its full weight beats the sibling only with anchor 3.
        // Gossip of the same certificate already maps to that one own().
        let parents = [(1, 0), (2, 1), (3, 2), (4, 1)];
        for sequence in [[4, 2, 1, 3], [3, 2, 1, 4]] {
            let mut cursor = sequence.into_iter().map(h);
            let mut score = Score::new(h(11), h(0), Uint512::ZERO, 4);
            let mut missing = true;
            for _ in 0..50 {
                let next = score.step(
                    h(0), h(90), |_| cursor.next(),
                    |at| Uint512::from(if at == h(2) { 3u64 } else if at == h(4) { 3 } else if at == h(0) { 0 } else { 1 }),
                    |lane, weight| {
                        if missing && lane.at == h(2) {
                            missing = false;
                            return Err(unavailable("pending accepted parent"));
                        }
                        let parent = |at| Ok(h(parents.iter().find(|(n, _)| h(*n) == at).unwrap().1));
                        lane.advance(weight, 2, Uint512::from(3u64), parent, parent)
                    },
                );
                if let Err(why) = next {
                    assert_eq!(why.kind(), io::ErrorKind::WouldBlock);
                    assert!(score.result().is_none());
                    continue;
                }
                if score.result().is_some() { break; }
            }
            assert!(!missing);
            assert_eq!(score.best.score, Uint512::from(5u64));
            assert_eq!(score.result(), Some((h(3), h(1))));
        }
    }

    #[test]
    fn restored_credit_suffix_preserves_ties_work_depth_and_uncredited_edges() {
        // Candidates 3 and 7 have the same total, but a different number
        // of positive descendants above 2. Nodes 4 and 6 have zero credit.
        let nodes = [(1, 0, 4u64), (2, 1, 3), (3, 2, 7), (4, 2, 0), (5, 4, 2), (6, 5, 0), (7, 6, 5), (8, 1, 1)];
        let run = |cap, depth, threshold: u64, reverse: bool| {
            let mut list = nodes.iter().filter(|n| n.2 != 0).map(|n| h(n.0)).collect::<Vec<_>>();
            if reverse {
                list.reverse();
            }
            let mut anchors = list.into_iter();
            let mut score = Score::new(h(9), h(0), Uint512::ZERO, cap);
            let mut reads = 0;
            for _ in 0..64 {
                score
                    .step(
                        h(0),
                        h(90),
                        |_| anchors.next(),
                        |at| nodes.iter().find(|n| h(n.0) == at).map_or(Uint512::ZERO, |n| Uint512::from(n.2)),
                        |lane, weight| {
                            reads += 1;
                            let parent = |at| Ok(h(nodes.iter().find(|n| h(n.0) == at).unwrap().1));
                            lane.advance(weight, depth, Uint512::from(threshold), parent, parent)
                        },
                    )
                    .unwrap();
                if let Some(result) = score.result() {
                    assert!(score.sums.rows.is_empty());
                    return (result, score.best.score, reads);
                }
            }
            panic!("history walk failed to finish");
        };
        for (depth, work, confirmed) in [(1, 5, 5), (2, 7, 2), (2, 8, 1), (3, 7, 1), (4, 1, 0), (1, 11, 0)] {
            let (full, total, reads) = run(0, depth, work, false);
            assert_eq!(full, (h(7), h(confirmed)));
            assert_eq!(total, Uint512::from(14u64));
            for cap in [1, 2, 6, 8] {
                for reverse in [false, true] {
                    let (heads, sum, actual) = run(cap, depth, work, reverse);
                    assert_eq!((heads, sum), (full, total));
                    if cap == 8 && !reverse {
                        assert!(actual < reads);
                    }
                }
            }
        }
    }

    #[test]
    fn incomplete_credit_history_never_supplies_an_ancestor_total_or_a_head() {
        let mut sums = CheckedSums { limit: 3, ..Default::default() };
        let mut first = start(h(3));
        sums.record(first);
        first.at = h(2);
        first.score = Uint512::from(5u64);
        sums.record(first);
        assert_eq!(sums.suffix(h(3)).unwrap(), None);
        assert_eq!(sums.suffix(h(2)).unwrap(), None);
        sums.commit(h(3), Uint512::from(11u64));
        assert_eq!(sums.suffix(h(2)).unwrap(), Some(Uint512::from(6u64)));
        // An overflowing junction is never a partial score or a winner.
        let mut score = Score::new(h(9), h(0), Uint512::ZERO, 4);
        score.sums = sums;
        score.current = Some(Candidate { at: h(2), score: Uint512::MAX, ..start(h(4)) });
        assert!(score.step(h(0), h(90), |_| unreachable!(), |_| Uint512::from(1u64), |_, _| unreachable!()).is_err());
        assert!(score.result().is_none());
        let mut fresh = Score::new(h(10), h(0), Uint512::ZERO, 4);
        assert_eq!(fresh.sums.suffix(h(2)).unwrap(), None);
        let missing = fresh.step(h(0), h(90), |_| Some(h(2)), |_| Uint512::from(1u64), |_, _| Err(unavailable("missing link")));
        assert!(missing.is_err());
        assert!(fresh.sums.rows.is_empty());
        assert!(fresh.result().is_none());
    }
}
