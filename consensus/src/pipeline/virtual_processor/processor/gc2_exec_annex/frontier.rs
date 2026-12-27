//! Local admission hints for direct EXEC attachments only. The importer
//! still runs the exact path, fold and permit checks for every trial.
use super::{
    BlockHash, Gc2Profile, PinnedGc2Header, VirtualStateProcessor, palw_exec_v2_window_ok, palw_execution_span_v1,
    rotation::{Page, WIDTH},
};
use crate::model::stores::{headers::HeaderStoreReader, tips::TipsStoreReader};
use kaspa_consensus_core::palw_gc2::profile::HistoryLimits;
use kaspa_consensus_core::{palw_exec_v2_anchor::PALW_EXEC_V2_MAX_HEADS, palw_state_v2::PalwChainStateV2};

const MAX_HOPS: usize = 64;

/// All raw and attached blocks must contain at least the coinbase. Parent
/// budget is monotone in the head count. Never start a trial that cannot
/// satisfy these structural bounds, even before mass and permits are known.
pub(super) fn trial_bounds(
    history: HistoryLimits,
    groups: usize,
    lane: u64,
    budget: impl Fn(u32) -> Option<u32>,
) -> Option<(usize, u32)> {
    let room = (history.max_merge_groups.min(history.max_accepted_transactions) as usize).checked_sub(groups)?;
    let max = room.min(lane.min(PALW_EXEC_V2_MAX_HEADS as u64) as usize);
    if max == 0 {
        return None;
    }
    let hops = budget(1)?;
    let limit = (2..=max).take_while(|&n| budget(n as u32).is_some()).count() + 1;
    Some((limit, hops))
}

struct Anchors {
    ids: [BlockHash; MAX_HOPS + 1],
    len: usize,
}

// Use the importing block's schedule width for BOTH scores, just as
// annex_plan does. The EXEC header score is not the physical anchor score.
fn in_window(anchor_daa: u64, importing_daa: u64, span: u64) -> bool {
    palw_exec_v2_window_ok(palw_execution_span_v1(anchor_daa, span), palw_execution_span_v1(importing_daa, span))
}

impl Anchors {
    /// Even a solitary attachment spends two edges. The remaining hops
    /// for that trial are an upper bound for every combined trial. Both
    /// the selected parent and the final reachable endpoint are eligible.
    fn collect(
        mut tip: BlockHash,
        bootstrap: BlockHash,
        mut hops: u32,
        mut previous: impl FnMut(BlockHash) -> Option<(BlockHash, bool)>,
    ) -> Option<Self> {
        let mut ids = [tip; MAX_HOPS + 1];
        // The last endpoint has no outgoing read in this walk. Leave it
        // for the full check, including when the initial budget is zero.
        let mut keep = [true; MAX_HOPS + 1];
        let mut len = 1;
        while hops > 0 && tip != bootstrap {
            if len == ids.len() {
                return None;
            }
            let (parent, timely) = previous(tip)?;
            keep[len - 1] = timely;
            tip = parent;
            if ids[..len].contains(&tip) {
                return None;
            }
            ids[len] = tip;
            len += 1;
            hops -= 1;
        }
        // Compact only after completing the walk. Stale points still
        // participate in cycle detection and never truncate the prefix.
        let mut retained = 0;
        for i in 0..len {
            if keep[i] {
                ids[retained] = ids[i];
                retained += 1;
            }
        }
        ids[..retained].sort_unstable();
        Some(Self { ids, len: retained })
    }

    fn allows(window: Option<&Self>, anchor: BlockHash) -> bool {
        window.is_none_or(|known| known.ids[..known.len].binary_search(&anchor).is_ok())
    }
}

impl VirtualStateProcessor {
    pub(super) fn annex_frontier(
        &self,
        state: &PalwChainStateV2,
        profile: Gc2Profile,
        parent: BlockHash,
        hops: u32,
        importing_daa: u64,
        span: u64,
    ) -> Option<Page> {
        // Include the optional parent walk in the scan revision. A slower
        // walk must not publish over a more recent completed traversal.
        let start = *self.gc2_annex_cursor.lock();
        let activation = profile.exec_annex_activation_daa()?;
        let contract = profile.id();
        let tips = self.body_tips_store.read().get().ok()?;
        // Do not hold the tips lock across the optional history walk. The
        // size observation is only a cost hint. Re-read the live frontier
        // below. Rebuild eligibility on every attempt, including reorgs.
        let crowded = tips.read().len() > WIDTH;
        let window = if crowded {
            Anchors::collect(parent, profile.manifest().bootstrap.block, hops, |block| {
                let header = self.headers_store.get_header(block).ok()?;
                let previous = PinnedGc2Header::read(profile, &header, block).ok()?.declared_security_parent();
                Some((previous, in_window(header.daa_score, importing_daa, span)))
            })
        } else {
            None
        };
        let tips = tips.read();
        let eligible = tips.iter().copied().filter_map(|id| {
            if !self.ghostdag_manager.is_round_block(id) || state.exec_v2_anchored_v1(&id) {
                return None;
            }
            let h = self.headers_store.get_header(id).ok()?;
            let anchor = h.gc2_extension.security_parent;
            // These are necessary conditions in PinnedGc2Header::read.
            // No per-tip body reads, signature checks or parent walks.
            (h.daa_score >= activation
                && h.gc2_extension.contract_id == contract
                && h.direct_parents() == [anchor]
                && Anchors::allows(window.as_ref(), anchor))
            .then_some((h.timestamp, id))
        });
        Some(Page::for_parent(start, parent, eligible))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> BlockHash {
        BlockHash::from_bytes([n; 64])
    }

    #[test]
    fn no_trial_can_exceed_group_lane_transaction_or_direct_reference_limits() {
        let history =
            HistoryLimits { max_merge_groups: 32, max_accepted_transactions: 64, max_parent_reads: 64, max_parent_edges: 128 };
        let budget = |n| 6u32.checked_sub(2 * n);
        assert_eq!(trial_bounds(history, 1, 8, budget), Some((3, 4)));
        assert_eq!(trial_bounds(history, 1, 1, budget), Some((1, 4)));
        assert_eq!(trial_bounds(history, 30, 8, budget), Some((2, 4)));
        assert_eq!(trial_bounds(HistoryLimits { max_accepted_transactions: 2, ..history }, 1, 8, budget), Some((1, 4)));
        assert_eq!(trial_bounds(history, 32, 8, |_| panic!()), None);
        assert_eq!(trial_bounds(history, 1, 0, |_| panic!()), None);
        assert_eq!(trial_bounds(history, 1, 8, |_| None), None);
        assert_eq!(trial_bounds(history, 1, u64::MAX, |_| Some(0)), Some((PALW_EXEC_V2_MAX_HEADS, 0)));
    }

    #[test]
    fn foreign_prefix_cannot_evict_the_only_reachable_tip_after_reorg() {
        let rank = |parent| {
            let window = Anchors::collect(parent, id(0), 1, |_| Some((id(0), true))).unwrap();
            let eligible = (1..=WIDTH as u8 + 1).rev().map(id).filter_map(|hash| {
                let anchor = if hash == id(1) { id(90) } else { id(91) };
                Anchors::allows(Some(&window), anchor).then_some((hash.as_bytes()[0] as u64, hash))
            });
            Page::scan(&Default::default(), eligible).tips().collect::<Vec<_>>()
        };
        assert_eq!(rank(id(90)), [id(1)]);
        let switched = rank(id(91));
        assert_eq!(switched.len(), WIDTH);
        assert_eq!(switched[0], id(WIDTH as u8 + 1));
        assert!(!switched.contains(&id(1)));
    }

    #[test]
    fn stale_anchors_do_not_displace_timely_orders_or_hide_the_unread_endpoint() {
        assert!(in_window(30, 30, 10));
        assert!(in_window(20, 30, 10));
        assert!(!in_window(19, 30, 10));
        assert!(!in_window(40, 30, 10));
        let window = Anchors::collect(id(4), id(0), 3, |tip| {
            let n = tip.as_bytes()[0];
            let score = match n {
                4 => 30,
                3 => 20,
                2 => 19,
                _ => panic!("read beyond budget"),
            };
            Some((id(n - 1), in_window(score, 30, 10)))
        })
        .unwrap();
        let eligible = (1..=WIDTH as u8 + 1).map(id).filter_map(|hash| {
            let anchor = if hash == id(1) { id(3) } else { id(2) };
            Anchors::allows(Some(&window), anchor).then_some((hash.as_bytes()[0] as u64, hash))
        });
        let picked = Page::scan(&Default::default(), eligible).tips().collect::<Vec<_>>();
        assert_eq!(picked, [id(1)]);
        assert!(Anchors::allows(Some(&window), id(1)));
        assert!(Anchors::allows(Some(&window), id(4)));
    }

    #[test]
    fn zero_and_exact_hops_include_the_endpoint_and_never_follow_bootstrap() {
        for (hops, floor) in [(0, 4), (2, 2), (3, 1), (u32::MAX, 1)] {
            let mut reads = 0u8;
            let window = Anchors::collect(id(4), id(1), hops, |tip| {
                assert_ne!(tip, id(1));
                reads += 1;
                Some((id(tip.as_bytes()[0] - 1), true))
            })
            .unwrap();
            assert_eq!(reads, 4 - floor);
            for n in 0..=5 {
                assert_eq!(Anchors::allows(Some(&window), id(n)), (floor..=4).contains(&n));
            }
        }
    }

    #[test]
    fn missing_cycle_or_excess_history_never_turns_a_partial_walk_into_exclusion() {
        let start = MAX_HOPS as u8 + 1;
        let walk = |budget| Anchors::collect(id(start), id(0), budget, |tip| Some((id(tip.as_bytes()[0] - 1), true)));
        let exact = walk(MAX_HOPS as u32).unwrap();
        assert!(Anchors::allows(Some(&exact), id(1)));
        assert!(!Anchors::allows(Some(&exact), id(0)));
        for partial in [
            walk(MAX_HOPS as u32 + 1),
            Anchors::collect(id(3), id(0), 2, |tip| (tip == id(3)).then_some((id(2), true))),
            Anchors::collect(id(3), id(0), 2, |tip| Some((tip, false))),
        ] {
            assert!(partial.is_none());
            assert!(Anchors::allows(partial.as_ref(), id(0)));
        }
    }
}
