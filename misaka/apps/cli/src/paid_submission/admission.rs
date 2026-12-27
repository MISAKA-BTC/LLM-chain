//! Scratch inventory for one unsigned Job. No chain funds are committed here.
use std::collections::HashSet;
use std::hash::Hash;

/// Publish no part of the candidate's grant inventory on a late conflict.
/// The only extra space is proportional to this Job's own inputs.
pub(super) fn stage_inputs<T: Copy + Eq + Hash>(
    spent: &mut HashSet<T>,
    fees: impl IntoIterator<Item = (T, u64, u64)>,
    replies: impl IntoIterator<Item = T>,
) -> Result<(), &'static str> {
    let mut staged = HashSet::new();
    for (point, value, cap) in fees {
        if value == 0 || cap == 0 || spent.contains(&point) || !staged.insert(point) {
            return Err("finite series repeats a fee input or has an empty/unfunded fee authorization");
        }
    }
    for point in replies {
        if spent.contains(&point) || !staged.insert(point) {
            return Err("finite series repeats a supplier response or fee input");
        }
    }
    spent.extend(staged);
    Ok(())
}

/// A fresh grant cannot spend an escrow, a reserved market exit, or
/// another native duty's fee. Keep all lock reads on one selected state.
pub(super) fn has_reservation(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    points: &[kaspa_consensus_core::tx::TransactionOutpoint],
) -> std::io::Result<bool> {
    let mut reserved = state.external_payout_conflicts(points)?;
    for point in points {
        reserved |= state.external_payout_reserved(point)?;
    }
    Ok(reserved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_collision_never_keeps_partial_grants() {
        for (fee, reply) in [((3, 10, 1), 4), ((2, 10, 1), 1), ((2, 10, 1), 3), ((2, 10, 1), 4), ((2, 10, 1), 2)] {
            let mut taken = HashSet::from([3]);
            assert!(stage_inputs(&mut taken, [(1, 10, 1), fee], [4, reply]).is_err());
            assert_eq!(taken, HashSet::from([3]));
            stage_inputs(&mut taken, [(1, 10, 1), (2, 10, 1)], [4, 5]).unwrap();
            assert_eq!(taken, HashSet::from([1, 2, 3, 4, 5]));
        }
    }

    #[test]
    fn malformed_authority_does_not_consume_earlier_inputs() {
        for fee in [(2, 0, 1), (2, 1, 0), (1, 1, 1)] {
            let mut taken = HashSet::new();
            assert!(stage_inputs(&mut taken, [(1, 10, 1), fee], []).is_err());
            assert!(taken.is_empty());
        }
    }
}
