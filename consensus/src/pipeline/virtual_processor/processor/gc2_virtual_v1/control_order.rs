//! W11 provisional ledger ranking only. The ordinary history distance is
//! retained for ancestry, execution and replay. Never feed this ordering
//! into the certified credit index, Work, depth, or Court clocks.
use super::super::gc2_ancestry_v1::{Gc2RouteContinuationV1, resume_route};
use super::super::palw_historical_state_v1::PalwHistoricalViewV1;
use super::{BlockHash, Gc2Profile, VirtualStateProcessor};
use kaspa_consensus_core::pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1;
use std::{cmp::Ordering, io};

type Tip = (u64, BlockHash);

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent accepted GC2 branch comparison")
}

/// Compare only the two suffixes above the common SecurityParent. Walking
/// all the way back to the secure head on each new child would repeatedly
/// reopen an arbitrarily long shared prefix.
struct Suffix {
    at: BlockHash,
    distance: u64,
    ordinary: u64,
    last_ordinary: Option<BlockHash>,
    child: Option<BlockHash>,
}

impl Suffix {
    fn new((distance, at): Tip) -> Self {
        Self { at, distance, ordinary: 0, last_ordinary: None, child: None }
    }

    fn step(&mut self, root: BlockHash, read: &mut impl FnMut(BlockHash) -> io::Result<(BlockHash, u8)>) -> io::Result<()> {
        if self.at == root || self.distance == 0 {
            return Err(invalid());
        }
        let (parent, algo) = read(self.at)?;
        if parent == self.at || parent == BlockHash::default() || (parent == root) != (self.distance == 1) {
            return Err(invalid());
        }
        if algo != POW_ALGO_ID_TB1_CONTROL_V1 {
            self.last_ordinary.get_or_insert(self.at);
            self.ordinary = self.ordinary.checked_add(1).ok_or_else(invalid)?;
        }
        self.child = Some(self.at);
        self.distance -= 1;
        self.at = parent;
        Ok(())
    }

    fn compare(&self, other: &Self) -> io::Result<Ordering> {
        if self.at != other.at || self.distance != other.distance {
            return Err(invalid());
        }
        // Across different ordinary histories use the previous longest
        // distance and ascending hash order, stripping *all* control rows
        // from the count and the trailing control suffix from the tie key.
        let rank = other.ordinary.cmp(&self.ordinary).then_with(|| self.last_ordinary.cmp(&other.last_ordinary));
        if rank != Ordering::Equal {
            return Ok(rank);
        }
        if self.last_ordinary.is_some() {
            return Err(invalid()); // identical ordinary hashes must already have joined
        }
        // Only controls separate these tips. A descendant advances the
        // same prefix. For siblings compare the first differing child,
        // never the number or hash of later controls on either branch.
        Ok(match (self.child, other.child) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        })
    }
}

struct Comparison {
    a: Suffix,
    b: Suffix,
    progress: u64,
}

impl Comparison {
    fn new(a: Tip, b: Tip) -> Self {
        Self { a: Suffix::new(a), b: Suffix::new(b), progress: 0 }
    }

    fn advance(
        &mut self,
        root: BlockHash,
        limit: u32,
        mut read: impl FnMut(BlockHash) -> io::Result<(BlockHash, u8)>,
    ) -> io::Result<Option<Ordering>> {
        if limit == 0 || root == BlockHash::default() {
            return Err(invalid());
        }
        // Each candidate already has a verified route to root. A distinct
        // descendant always precedes this fallback, even before any work.
        if self.a.at == root && self.a.child.is_none() || self.b.at == root && self.b.child.is_none() {
            if (self.a.at == root) != (self.a.distance == 0) || (self.b.at == root) != (self.b.distance == 0) {
                return Err(invalid());
            }
            return Ok(Some((self.a.at == root).cmp(&(self.b.at == root))));
        }
        for _ in 0..limit {
            if self.a.at == self.b.at {
                break;
            }
            let cursor = if self.a.distance >= self.b.distance { &mut self.a } else { &mut self.b };
            cursor.step(root, &mut read)?;
            self.progress = self.progress.checked_add(1).ok_or_else(invalid)?;
        }
        if self.a.at == self.b.at { self.a.compare(&self.b).map(Some) } else { Ok(None) }
    }
}

/// Fallible binary insertion. A missing selected edge aborts the entire
/// calculation instead of falling back to physical length or arrival order.
fn order(tips: &mut [Tip], mut compare: impl FnMut(Tip, Tip) -> io::Result<Ordering>) -> io::Result<()> {
    for i in 1..tips.len() {
        let (mut low, mut high) = (0, i);
        while low < high {
            let mid = low + (high - low) / 2;
            if compare(tips[i], tips[mid])? == Ordering::Less {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        tips[low..=i].rotate_right(1);
    }
    Ok(())
}

impl VirtualStateProcessor {
    pub(super) fn order_control_tips(
        &self,
        profile: Gc2Profile,
        winner: BlockHash,
        tips: &mut [Tip],
        view: PalwHistoricalViewV1,
    ) -> io::Result<()> {
        let limits = profile.manifest().history;
        let limit = limits.max_parent_reads.min(limits.max_parent_edges);
        self.check_palw_historical_view_v1(&view)?;
        let scope = view.chain_history_scope_v1();
        let check = || {
            self.check_shutdown_boundary().map_err(|_| io::Error::from(io::ErrorKind::Interrupted))?;
            self.check_palw_historical_view_v1(&view)
        };
        order(tips, |a, b| {
            let mut comparison = Comparison::new(a, b);
            resume_route(scope, check, || {
                let result = comparison.advance(winner, limit, |at| self.gc2_parent_and_algo_checked_v1(at));
                check()?;
                result?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::WouldBlock, Gc2RouteContinuationV1 { progress: comparison.progress, scope })
                })
            })
        })?;
        check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::pow_layer0::{POW_ALGO_ID_HEARTBEAT_V1 as NORMAL, POW_ALGO_ID_TB1_CONTROL_V1 as CONTROL};

    fn h(n: u8) -> BlockHash {
        BlockHash::from_bytes([n; 64])
    }
    fn tip(distance: u64, id: u8) -> Tip {
        (distance, h(id))
    }

    fn run(rows: &[(u8, u8, u8)], tips: &mut [Tip], limit: u32) -> io::Result<()> {
        order(tips, |a, b| {
            let mut comparison = Comparison::new(a, b);
            loop {
                if let Some(result) = comparison.advance(h(1), limit, |at| {
                    let (_, parent, algo) =
                        rows.iter().find(|row| h(row.0) == at).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
                    Ok((h(*parent), *algo))
                })? {
                    return Ok(result);
                }
            }
        })
    }

    #[test]
    fn control_rows_do_not_rank_an_ordinary_fork_or_replace_its_tie_key() {
        // A has more links but only one ordinary row. B and C both have
        // two. C's ordinary tip wins even if B appends a lower control hash.
        let rows = [
            (8, 1, NORMAL),
            (9, 8, CONTROL),
            (10, 9, CONTROL),
            (11, 10, CONTROL),
            (18, 1, NORMAL),
            (22, 18, NORMAL),
            (2, 22, CONTROL),
            (33, 1, NORMAL),
            (21, 33, NORMAL),
        ];
        let expected = [tip(2, 21), tip(3, 2), tip(2, 22), tip(4, 11), tip(0, 1)];
        for limit in [1, 2, 32] {
            for first in 0..expected.len() {
                let mut actual = expected;
                actual.rotate_left(first);
                actual.reverse();
                run(&rows, &mut actual, limit).unwrap();
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn interior_control_rows_do_not_extend_the_ordinary_distance() {
        let rows = [(7, 1, CONTROL), (8, 7, NORMAL), (9, 8, CONTROL), (44, 9, NORMAL), (6, 1, NORMAL), (22, 6, NORMAL)];
        let mut tips = [tip(4, 44), tip(2, 22)];
        run(&rows, &mut tips, 1).unwrap();
        assert_eq!(tips, [tip(2, 22), tip(4, 44)]);
    }

    #[test]
    fn common_control_prefix_advances_only_by_ancestry() {
        let rows = [(11, 1, NORMAL), (12, 11, CONTROL), (30, 12, CONTROL), (20, 12, CONTROL), (4, 30, CONTROL), (2, 4, CONTROL)];
        let mut tips = [tip(2, 12), tip(5, 2), tip(1, 11), tip(3, 30), tip(3, 20)];
        run(&rows, &mut tips, 1).unwrap();
        assert_eq!(tips, [tip(3, 20), tip(5, 2), tip(3, 30), tip(2, 12), tip(1, 11)]);
    }

    #[test]
    fn ordinary_branches_keep_distance_then_hash_and_never_reopen_the_common_prefix() {
        let rows = [(15, 4, NORMAL), (16, 4, NORMAL), (18, 16, NORMAL)];
        let mut tips = [tip(201, 16), tip(201, 15), tip(202, 18)];
        run(&rows, &mut tips, 1).unwrap();
        assert_eq!(tips, [tip(202, 18), tip(201, 15), tip(201, 16)]);
    }

    #[test]
    fn unreadable_or_inconsistent_accepted_history_cannot_supply_a_rank() {
        let mut tips = [tip(1, 2), tip(2, 3)];
        assert_eq!(run(&[], &mut tips, 1).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(run(&[(3, 3, CONTROL)], &mut tips, 1).is_err());
        assert!(run(&[(3, 1, CONTROL)], &mut tips, 1).is_err());
        assert!(run(&[(3, 2, CONTROL)], &mut tips, 0).is_err());
        let mut same = [tip(1, 2), tip(3, 2)];
        assert!(run(&[], &mut same, 1).is_err());
    }
}
