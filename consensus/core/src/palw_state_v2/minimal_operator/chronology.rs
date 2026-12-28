//! Cross-check the retained selected-chain points used by minimal reviews.
//! Local consistency does not replace selected ancestry authentication at intake.
use super::{INVALID, PalwBlockContextV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateV2Error, invalid, io, point_at_or_before};

/// Equal Blue binds the entire parent. A later registration or delegation
/// must not contribute even if DAA has not changed since the snapshot.
pub(super) fn included(accepted: PalwBlockContextV2, cut: PalwBlockContextV2) -> io::Result<bool> {
    if accepted.blue_score > cut.blue_score {
        return Ok(false);
    }
    if !point_at_or_before(accepted, cut) {
        return Err(invalid("operator evidence disagrees with the frozen selected parent"));
    }
    Ok(true)
}

/// Check the immutable delegation as soon as the offer is restored. A
/// later handover or release of the Miner Bond cannot change its owner.
pub(in crate::palw_state_v2) fn original_owner(
    frozen: &[u8; 2592],
    owner: &[u8; 2592],
    parent: PalwBlockContextV2,
    accepted: PalwBlockContextV2,
) -> bool {
    frozen == owner && parent.blue_score < accepted.blue_score && point_at_or_before(parent, accepted)
}

/// The same forward journal is used for undo and redo. An operator's
/// signed source must be the exact old point of the single transition.
pub(super) fn check_edge(delta: &PalwStateDeltaV2, source: PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let mut edges = delta.entries.iter().filter_map(|entry| match entry {
        PalwDeltaEntryV2::LastPoint { old, new } => Some((*old, *new)),
        _ => None,
    });
    if edges.next() != Some((Some(source), Some(delta.point))) || edges.next().is_some() {
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Hash64;

    fn point(n: u64) -> PalwBlockContextV2 {
        PalwBlockContextV2 { block: Hash64::from_u64_word(n), daa_score: 10, blue_score: n, subsidy: 17 }
    }

    #[test]
    fn operator_prefix_skips_later_same_daa_and_rejects_conflicting_parent_coordinates() {
        let cut = point(9);
        assert!(included(point(2), cut).unwrap());
        assert!(included(cut, cut).unwrap());
        assert!(!included(point(12), cut).unwrap());
        for other in [
            PalwBlockContextV2 { block: point(8).block, ..cut },
            PalwBlockContextV2 { daa_score: 9, ..cut },
            PalwBlockContextV2 { subsidy: 18, ..cut },
            PalwBlockContextV2 { daa_score: 11, ..point(2) },
            PalwBlockContextV2 { block: cut.block, ..point(2) },
        ] {
            assert!(included(other, cut).is_err());
        }
    }

    #[test]
    fn first_retained_job_checks_the_owner_and_original_clock_before_another_review() {
        let owner = [1; 2592];
        assert!(original_owner(&owner, &owner, point(2), point(9)));
        assert!(!original_owner(&owner, &[2; 2592], point(2), point(9)));
        assert!(!original_owner(&owner, &owner, point(9), point(9)));
        assert!(!original_owner(&owner, &owner, point(2), PalwBlockContextV2 { daa_score: 9, ..point(9) }));
    }

    #[test]
    fn operator_transition_requires_one_exact_pair_of_selected_points() {
        let source = point(4);
        let accepted = point(8);
        let edge = |old, new| PalwDeltaEntryV2::LastPoint { old, new };
        let pair = || edge(Some(source), Some(accepted));
        let check = |entries| check_edge(&PalwStateDeltaV2 { point: accepted, entries }, source);
        check(vec![pair()]).unwrap();
        assert!(check(vec![]).is_err());
        assert!(check(vec![pair(), pair()]).is_err());
        assert!(check(vec![edge(None, Some(accepted))]).is_err());
        assert!(check(vec![edge(Some(source), Some(point(10)))]).is_err());
        let sibling = PalwBlockContextV2 { block: point(5).block, ..source };
        assert!(check(vec![edge(Some(sibling), Some(accepted))]).is_err());
    }
}
