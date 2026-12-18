//! A successful submission can still be a red, a pending block, or a
//! disqualified block. Only count a beat observed on this node's selected
//! chain after virtual resolution. This is not a finality observation.
use kaspa_consensus_core::{Hash64, blockstatus::BlockStatus};

pub(super) fn root_preserved(v2: bool, original: Hash64, adapted: Hash64) -> bool {
    !v2 || (original != Hash64::default() && original == adapted)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Observation {
    Selected,
    Side,
    Pending,
    Rejected,
    Unknown,
}

pub(super) fn observe(status: Option<BlockStatus>, selected: impl FnOnce() -> Option<bool>) -> Observation {
    use BlockStatus::*;
    match status {
        Some(StatusUTXOValid) => match selected() {
            Some(true) => Observation::Selected,
            Some(false) => Observation::Side,
            None => Observation::Unknown,
        },
        Some(StatusUTXOPendingVerification) => Observation::Pending,
        Some(StatusDisqualifiedFromChain | StatusInvalid) => Observation::Rejected,
        Some(StatusHeaderOnly) | None => Observation::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use BlockStatus::*;

    #[test]
    fn v2_requires_a_nonzero_unchanged_parent_commitment() {
        let root = Hash64::from_u64_word(1);
        let none = Hash64::default();
        assert!(root_preserved(true, root, root));
        assert!(root_preserved(false, none, none));
        assert!(!root_preserved(true, none, none));
        assert!(!root_preserved(true, none, root));
        assert!(!root_preserved(true, root, none));
        assert!(!root_preserved(true, root, Hash64::from_u64_word(2)));
    }

    #[test]
    fn submitted_disqualified_or_unverified_body_does_not_count_as_a_beat() {
        // A disqualified heartbeat still has a body and can be relayed.
        assert!(StatusDisqualifiedFromChain.has_block_body());
        for (status, expected) in [
            (Some(StatusDisqualifiedFromChain), Observation::Rejected),
            (Some(StatusInvalid), Observation::Rejected),
            (Some(StatusUTXOPendingVerification), Observation::Pending),
            (Some(StatusHeaderOnly), Observation::Unknown),
            (None, Observation::Unknown),
        ] {
            assert_eq!(observe(status, || panic!("membership cannot turn this into success")), expected);
        }
    }

    #[test]
    fn utxo_valid_requires_explicit_selected_membership_at_observation() {
        assert_eq!(observe(Some(StatusUTXOValid), || Some(true)), Observation::Selected);
        assert_eq!(observe(Some(StatusUTXOValid), || Some(false)), Observation::Side);
        assert_eq!(observe(Some(StatusUTXOValid), || None), Observation::Unknown);
    }
}
