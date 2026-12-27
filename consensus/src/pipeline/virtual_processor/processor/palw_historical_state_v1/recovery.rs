//! Restore detached native state at an archived certificate's own acceptance.
//! Only an accepted route to the same adopted block supplies a distance.
//! No candidate parent, score approximation or peer-supplied height is used.
use super::*;

fn move_up(mut at: BlockHash, n: u64, parent: &mut impl FnMut(BlockHash) -> io::Result<BlockHash>) -> io::Result<BlockHash> {
    for _ in 0..n {
        let next = parent(at)?;
        if next == at || next == BlockHash::default() {
            return Err(invalid("invalid GC2 history edge"));
        }
        at = next;
    }
    Ok(at)
}

// The right branch must be replayed oldest first. Split its length in
// half at each level. At most 65 call frames and one native state, even
// when the retained sibling is far older than a single parent-read slice.
fn attach(
    low: BlockHash,
    high: BlockHash,
    edges: u64,
    parent: &mut impl FnMut(BlockHash) -> io::Result<BlockHash>,
    fold: &mut impl FnMut(BlockHash, BlockHash, bool) -> io::Result<()>,
) -> io::Result<()> {
    if edges == 0 {
        return if low == high { Ok(()) } else { Err(invalid("disconnected empty GC2 replay")) };
    }
    if edges == 1 {
        if move_up(high, 1, parent)? != low {
            return Err(invalid("GC2 redo parent changed"));
        }
        return fold(high, low, false);
    }
    let right = edges / 2;
    let middle = move_up(high, right, parent)?;
    attach(low, middle, edges - right, parent, fold)?;
    attach(middle, high, right, parent, fold)
}

fn replay(
    (mut left, mut l): (BlockHash, u64),
    (mut right, mut r): (BlockHash, u64),
    mut parent: impl FnMut(BlockHash) -> io::Result<BlockHash>,
    mut fold: impl FnMut(BlockHash, BlockHash, bool) -> io::Result<()>,
) -> io::Result<()> {
    let target = right;
    let depth = r;
    while left != right {
        if l == 0 && r == 0 {
            return Err(invalid("GC2 history paths do not join"));
        }
        let detach = l >= r;
        let ascend = r >= l;
        if detach {
            let previous = move_up(left, 1, &mut parent)?;
            fold(left, previous, true)?;
            left = previous;
            l -= 1;
        }
        if ascend {
            right = move_up(right, 1, &mut parent)?;
            r -= 1;
        }
    }
    if l != r {
        return Err(invalid("GC2 history depths disagree at join"));
    }
    attach(left, target, depth - r, &mut parent, &mut fold)
}

impl VirtualStateProcessor {
    pub(super) fn replay_archived_state_v1(
        &self,
        store: &DbPalwStateV2Store,
        key: HistoricalStateKeyV1,
        from: BlockHash,
        initial: NativeChainStateV1,
    ) -> io::Result<NativeChainStateV1> {
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("missing native state params"))?;
        let profile = self.native_redemption_params_v33.isolated_gc2_profile().ok_or_else(|| pending("missing GC2 profile"))?;
        let adopted = profile.manifest().bootstrap.block;
        let anchor = if from != adopted
            && key.pruning_snapshot.is_some_and(|(at, _)| at == from)
            && self.gc2_is_chain_ancestor_checked_v1(from, adopted)?
        {
            // A served snapshot can predate the GC2 audit. Confirm that
            // both the original audit and this older table lie on the route.
            self.gc2_recovery_distance_v1(profile, key.view, adopted, key.target)?;
            from
        } else {
            adopted
        };
        let guard = || self.gc2_recovery_guard_v1(key.view);
        let depth = |block| self.gc2_recovery_distance_v1(profile, key.view, anchor, block);
        let mut state = Some(initial);
        let mut remaining = 0;
        replay(
            (from, depth(from)?),
            (key.target, depth(key.target)?),
            |block| {
                if remaining == 0 {
                    guard()?;
                    remaining = profile.manifest().history.max_parent_reads;
                    if remaining == 0 {
                        return Err(invalid("empty GC2 read slice"));
                    }
                    std::thread::yield_now();
                }
                remaining -= 1;
                self.gc2_security_parent_inner_checked_v1(block)
            },
            |child, parent, undo| {
                let (before, after) = if undo { (child, parent) } else { (parent, child) };
                let input = state.take().ok_or_else(|| invalid("missing GC2 detached state"))?;
                if input.last_point().map(|p| p.block) != Some(before) {
                    return Err(invalid("GC2 historical delta starts on another branch"));
                }
                let step = std::slice::from_ref(&child);
                let next = if undo {
                    walk_chain_path_retained_v1(store, params, input, step, &[])
                } else {
                    walk_chain_path_retained_v1(store, params, input, &[], step)
                }
                .map_err(walk_error)?;
                if next.last_point().map(|p| p.block) != Some(after) {
                    return Err(invalid("GC2 historical delta ends on another branch"));
                }
                state = Some(next);
                Ok(())
            },
        )?;
        guard()?;
        state.ok_or_else(|| invalid("missing restored GC2 history"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> BlockHash {
        BlockHash::from_u64_word(n)
    }

    #[test]
    fn archived_fork_replays_only_the_two_suffixes_in_contract_order() {
        let mut steps = Vec::new();
        let parent = |at| match at {
            x if x == h(9) => Ok(h(8)),
            x if x == h(8) => Ok(h(2)),
            x if x == h(5) => Ok(h(4)),
            x if x == h(4) => Ok(h(3)),
            x if x == h(3) => Ok(h(2)),
            _ => panic!("read below common prefix"),
        };
        replay((h(9), 3), (h(5), 4), parent, |child, _, undo| {
            steps.push((child, undo));
            Ok(())
        })
        .unwrap();
        assert_eq!(steps, [(h(9), true), (h(8), true), (h(3), false), (h(4), false), (h(5), false)]);
        assert!(
            replay((h(9), 3), (h(5), 4), parent, |child, _, _| { if child == h(4) { Err(pending("missing delta")) } else { Ok(()) } })
                .is_err()
        );
        assert!(replay((h(9), 3), (h(8), 1), parent, |_, _, _| Ok(())).is_err());
    }

    #[test]
    fn long_history_replays_in_order_without_allocating_a_path() {
        let mut next = 2;
        let mut calls = 0u64;
        let end = 4097;
        replay(
            (h(1), 0),
            (h(end), end - 1),
            |id| {
                calls += 1;
                let number = id.to_le_u64()[7];
                Ok(h(number.checked_sub(1).unwrap()))
            },
            |child, parent, undo| {
                assert!(!undo);
                assert_eq!((child, parent), (h(next), h(next - 1)));
                next += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(next, end + 1);
        assert!(calls <= 16 * end);
    }

    #[test]
    fn archived_redo_rechecks_the_join_and_each_parent() {
        let mut calls = 0;
        let mut steps = 0;
        let result = replay(
            (h(1), 0),
            (h(2), 1),
            |_| {
                calls += 1;
                Ok(if calls == 1 { h(1) } else { h(3) })
            },
            |_, _, _| {
                steps += 1;
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(steps, 0);
        assert!(replay((h(1), 0), (h(3), 0), |_| unreachable!(), |_, _, _| unreachable!()).is_err());
    }
}
