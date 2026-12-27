//! Match fast_jobs::project_offer on a selected parent. The native
//! preflight still checks the exact economic snapshot before use.
use kaspa_consensus_core::{Hash64, api::ConsensusApi, errors::consensus::ConsensusError, palw_fast_final600::cycle::CycleLeaseV1};
use std::io;

pub(super) fn selected(native: &dyn ConsensusApi, version: u16, source: Hash64, tip: Hash64) -> io::Result<bool> {
    if CycleLeaseV1::resident_version(version) {
        // offer_scores has already checked that the borrowed state is
        // exactly this tip. No historical link is needed for that source.
        if source == tip {
            return Ok(true);
        }
        return match kaspa_consensus_core::palw_state_v2::fast_cycle::selected_ancestor(native, version, source, tip) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(false),
            result => result,
        };
    }
    // Keep the original non-resident lookup and its narrow missing-header
    // exception. No checked-reader failure may fall back to this branch.
    match native.is_chain_ancestor_of(source, tip) {
        Err(ConsensusError::HeaderNotFound(hash)) if hash == source && hash != tip => Ok(false),
        result => result.map_err(io::Error::other),
    }
}

#[cfg(test)]
mod tests {
    use super::super::dispatch::{self, Lane};
    use super::*;
    use kaspa_consensus_core::errors::consensus::ConsensusResult;

    struct Checked(Result<bool, io::ErrorKind>);

    impl ConsensusApi for Checked {
        fn palw_gc2_checked_ancestor_v1(&self, source: Hash64, tip: Hash64) -> io::Result<bool> {
            assert_eq!(tip, h(3));
            if source == h(2) {
                return Ok(true);
            }
            assert_eq!(source, h(1));
            self.0.map_err(io::Error::from)
        }
    }

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn resident_gap_defers_only_its_lane_and_rechecks_on_recovery() {
        for first in [Lane::Pending, Lane::Signed] {
            for outcome in [Ok(false), Err(io::ErrorKind::WouldBlock)] {
                let mut next = first;
                let mut seen = vec![];
                let candidate = dispatch::retained(&mut next, true, |lane| {
                    seen.push(lane);
                    let source = if lane == first { h(1) } else { h(2) };
                    Ok(selected(&Checked(outcome), CycleLeaseV1::RESIDENT, source, h(3))?.then_some(source))
                })
                .unwrap();
                assert_eq!(candidate, Some(h(2)));
                assert_eq!(seen.len(), 2);
                assert_eq!(seen[0], first);
                assert_ne!(seen[1], first);
                assert!(selected(&Checked(Ok(true)), CycleLeaseV1::RESIDENT, h(1), h(3)).unwrap());
            }
        }
    }

    #[test]
    fn checked_reader_failures_abort_the_pass_without_legacy_fallback() {
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::NotFound, io::ErrorKind::Unsupported, io::ErrorKind::PermissionDenied]
        {
            let mut next = Lane::Pending;
            let result = dispatch::retained(&mut next, true, |lane| {
                assert_eq!(lane, Lane::Pending);
                Ok(selected(&Checked(Err(kind)), CycleLeaseV1::RESIDENT, h(1), h(3))?.then_some(()))
            });
            assert_eq!(result.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn selected_parent_needs_no_link_but_legacy_missing_header_must_be_exact() {
        struct Legacy(Hash64);
        impl ConsensusApi for Legacy {
            fn is_chain_ancestor_of(&self, _: Hash64, _: Hash64) -> ConsensusResult<bool> {
                Err(ConsensusError::HeaderNotFound(self.0))
            }
        }
        assert!(selected(&Legacy(h(3)), CycleLeaseV1::RESIDENT, h(3), h(3)).unwrap());
        for version in [1, CycleLeaseV1::INDEPENDENT] {
            assert!(!selected(&Legacy(h(1)), version, h(1), h(3)).unwrap());
            assert!(selected(&Legacy(h(2)), version, h(1), h(3)).is_err());
            assert!(selected(&Legacy(h(3)), version, h(1), h(3)).is_err());
            assert!(selected(&Legacy(h(3)), version, h(3), h(3)).is_err());
        }
    }
}
