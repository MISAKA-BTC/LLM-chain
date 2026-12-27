//! History checks for a source relative to an already authenticated parent.
use super::{ConsensusApi, CycleLeaseV1, Hash64, io};

/// Only a known fork returns false on V3. A missing retained link must
/// remain distinguishable from both a fork and corrupted state.
pub fn selected_ancestor(native: &dyn ConsensusApi, version: u16, source: Hash64, parent: Hash64) -> io::Result<bool> {
    if source == parent {
        return Ok(true);
    }
    if CycleLeaseV1::resident_version(version) {
        native.palw_gc2_checked_ancestor_v1(source, parent)
    } else {
        native.is_chain_ancestor_of(source, parent).map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::consensus::ConsensusResult;

    struct History(Result<bool, io::ErrorKind>);

    impl ConsensusApi for History {
        fn palw_gc2_checked_ancestor_v1(&self, source: Hash64, parent: Hash64) -> io::Result<bool> {
            assert_eq!((source, parent), (Hash64::from_u64_word(1), Hash64::from_u64_word(2)));
            self.0.map_err(io::Error::from)
        }

        fn is_chain_ancestor_of(&self, _: Hash64, _: Hash64) -> ConsensusResult<bool> {
            Ok(true)
        }
    }

    #[test]
    fn retained_history_preserves_fork_missing_and_corruption() {
        let h = Hash64::from_u64_word;
        let check = |result| selected_ancestor(&History(result), CycleLeaseV1::RESIDENT, h(1), h(2));
        for known in [true, false] {
            assert_eq!(check(Ok(known)).unwrap(), known);
        }
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData, io::ErrorKind::Unsupported] {
            assert_eq!(check(Err(kind)).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn same_parent_and_legacy_need_no_retained_lookup() {
        let h = Hash64::from_u64_word;
        let history = History(Err(io::ErrorKind::Unsupported));
        assert!(selected_ancestor(&history, CycleLeaseV1::RESIDENT, h(2), h(2)).unwrap());
        assert!(selected_ancestor(&history, CycleLeaseV1::INDEPENDENT, h(1), h(2)).unwrap());
    }
}
