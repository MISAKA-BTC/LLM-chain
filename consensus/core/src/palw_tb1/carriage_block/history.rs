//! Reconstruct the physical slot frontier from accepted GC2 links. Never
//! take a local signing file, the highest received packet or the wall clock
//! as evidence of a selected slot. A missing prefix is not an empty prefix.
use super::*;
use crate::{api::ConsensusApi, palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2};

fn pending() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "selected TB1 control history unavailable")
}

/// Scope this read to one immutable tip. get_selected_parent_hash on the
/// native reader checks the GC2 execution history, including on cold reads.
pub fn selected_parent(params: &Params, state: &PalwChainStateV2, history: &dyn ConsensusApi) -> io::Result<SelectedParent> {
    carriage_genesis::check(params)?;
    let rules = params.palw_tb1_carriage.ok_or_else(invalid)?;
    let config = Config::selected(params)?;
    let point = state.last_point().ok_or_else(pending)?;
    let gc2 = params.isolated_gc2_profile_at(point.daa_score).ok_or_else(pending)?;
    let profile = params.palw_fast_final600_at(point.daa_score).ok_or_else(pending)?;
    let elapsed = state.selected_rate_clock_ms()?.ok_or_else(pending)?;
    let clock = profile.consensus_time(elapsed).map_err(io::Error::other)?;
    let root = PalwCommittedOpeningV2::of(state, params).ok_or_else(pending)?.committed_root();
    let limits = gc2.manifest().history;
    let last_slot = frontier(
        point.block,
        point.blue_score,
        point.daa_score,
        config.open_daa,
        limits.max_parent_reads.min(limits.max_parent_edges),
        |id| {
            let h = history.get_header(id).map_err(|_| pending())?;
            if h.hash != id || crate::hashing::header::hash(&h) != id {
                return Err(invalid());
            }
            if h.daa_score < config.open_daa || !gc2.active_at(h.daa_score) {
                return Ok((h.blue_score, h.daa_score, Step::Before));
            }
            let pinned = PinnedGc2Header::read(gc2, &h, id).map_err(|_| invalid())?;
            let parent = history.get_selected_parent_hash(id).map_err(|_| pending())?;
            if pinned.declared_security_parent() != parent {
                return Err(invalid());
            }
            let step = if h.pow_algo_id == POW_ALGO_ID_TB1_CONTROL_V1 {
                decode(&h.palw_commitment)?;
                let slot = rules.slot(h.timestamp)?;
                if !rules.proposal_window(slot)?.contains(&h.timestamp) {
                    return Err(invalid());
                }
                Step::Consumed(slot)
            } else {
                Step::Parent(parent)
            };
            Ok((h.blue_score, h.daa_score, step))
        },
    )?;
    Ok(SelectedParent {
        network: profile.network,
        genesis: params.genesis.hash,
        rules: rules.id(),
        block: point.block,
        state_root: root,
        clock_ms: clock.0,
        daa: point.daa_score,
        last_slot,
    })
}

enum Step {
    Before,
    Consumed(u64),
    Parent(Hash64),
}
fn frontier(
    mut id: Hash64,
    blue: u64,
    daa: u64,
    open: u64,
    limit: u32,
    mut read: impl FnMut(Hash64) -> io::Result<(u64, u64, Step)>,
) -> io::Result<Option<u64>> {
    let mut child = None;
    for _ in 0..limit {
        if id == Hash64::default() {
            return Err(invalid());
        }
        let (b, d, step) = read(id)?;
        if child.map_or((blue, daa) != (b, d), |(cb, cd)| b >= cb || d > cd) {
            return Err(invalid());
        }
        match step {
            Step::Before => return Ok(None),
            Step::Consumed(slot) if d >= open => return Ok(Some(slot)),
            Step::Parent(parent) if parent != id && d >= open => {
                id = parent;
                child = Some((b, d));
            }
            _ => return Err(invalid()),
        }
    }
    Err(pending())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    #[test]
    fn only_selected_ancestry_restores_slots_and_missing_history_stops() {
        let read = |id| {
            if id == h(4) {
                Ok((10, 7, Step::Parent(h(2))))
            } else if id == h(3) {
                Ok((10, 7, Step::Consumed(99)))
            } else if id == h(2) {
                Ok((9, 7, Step::Consumed(12)))
            } else {
                Err(pending())
            }
        };
        assert_eq!(frontier(h(3), 10, 7, 5, 2, read).unwrap(), Some(99));
        assert_eq!(frontier(h(4), 10, 7, 5, 2, read).unwrap(), Some(12));
        assert_eq!(frontier(h(4), 10, 7, 5, 1, read).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(frontier(h(1), 10, 7, 5, 4, read).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(frontier(h(1), 8, 4, 5, 1, |_| Ok((8, 4, Step::Before))).unwrap(), None);
        assert!(frontier(h(4), 11, 7, 5, 2, read).is_err());
        assert!(frontier(h(4), 10, 7, 5, 2, |_| Ok((10, 7, Step::Parent(h(2))))).is_err());
    }
}
