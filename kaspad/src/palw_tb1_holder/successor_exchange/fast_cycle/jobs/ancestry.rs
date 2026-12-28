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

// Never infer the cause of a generic preflight wait. A separately
// confirmed missing input is sufficient to defer (never approve) this
// retained offer. If it is readable, preserve the original error.
pub(super) fn retained_preflight(
    checked: io::Result<bool>,
    resident: bool,
    available: impl FnOnce() -> io::Result<bool>,
) -> io::Result<bool> {
    match checked {
        Err(error) if resident && error.kind() == io::ErrorKind::WouldBlock => {
            if available()? {
                Err(error)
            } else {
                Ok(false)
            }
        }
        other => other,
    }
}

// Only a wait before the checked source callback can establish a gap.
// A callback or post-read failure always ends this pass.
pub(super) fn source_available(
    source: Hash64,
    tip: Hash64,
    current: impl Fn() -> io::Result<()>,
    read: impl FnOnce(&mut dyn FnMut(Option<Hash64>) -> io::Result<()>) -> io::Result<()>,
) -> io::Result<bool> {
    if source == tip {
        return Ok(true);
    }
    current()?;
    let mut seen = false;
    let result = read(&mut |block| {
        if std::mem::replace(&mut seen, true) || block != Some(source) {
            return Err(super::bad("retained Job history changed its source"));
        }
        Ok(())
    });
    let available = match result {
        Err(error) if !seen && error.kind() == io::ErrorKind::WouldBlock => false,
        Err(error) => return Err(error),
        Ok(()) if !seen => return Err(io::ErrorKind::WouldBlock.into()),
        Ok(()) => true,
    };
    current()?;
    Ok(available)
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
    fn only_resident_preflight_wait_probes_history_and_cannot_grant_admission() {
        for ready in [true, false] {
            assert_eq!(retained_preflight(Ok(ready), true, || panic!()).unwrap(), ready);
        }
        let wait = || Err(io::Error::new(io::ErrorKind::WouldBlock, "original pending read"));
        assert_eq!(retained_preflight(wait(), false, || panic!()).unwrap_err().to_string(), "original pending read");
        assert_eq!(retained_preflight(wait(), true, || Ok(true)).unwrap_err().to_string(), "original pending read");
        assert!(!retained_preflight(wait(), true, || Ok(false)).unwrap());
        let error = retained_preflight(wait(), true, || Err(io::ErrorKind::InvalidData.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let hard = Err(io::ErrorKind::InvalidData.into());
        assert_eq!(retained_preflight(hard, true, || panic!()).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn known_ancestor_without_post_state_yields_to_the_other_lane_then_recovers() {
        for first in [Lane::Pending, Lane::Signed] {
            let mut next = first;
            let mut visited = Vec::new();
            let chosen = dispatch::retained(&mut next, true, |lane| {
                let source = if lane == first { h(1) } else { h(2) };
                assert!(selected(&Checked(Ok(true)), CycleLeaseV1::CERTIFIED_SUCCESSOR, source, h(3))?);
                visited.push(source);
                let available = source_available(
                    source,
                    h(3),
                    || Ok(()),
                    |visit| {
                        if source == h(1) {
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                        visit(Some(source))
                    },
                )?;
                Ok(available.then_some(source))
            })
            .unwrap();
            assert_eq!(chosen, Some(h(2)));
            assert_eq!(visited, [h(1), h(2)]);
            assert!(source_available(h(1), h(3), || Ok(()), |visit| visit(Some(h(1)))).unwrap());
        }
        assert!(source_available(h(3), h(3), || panic!(), |_| panic!()).unwrap());
    }

    #[test]
    fn a_gap_in_each_retained_lane_leaves_the_fresh_probe_reachable() {
        let mut next = Lane::Signed;
        let mut seen = Vec::new();
        let retained = dispatch::retained(&mut next, true, |lane| {
            seen.push(lane);
            let source = if lane == Lane::Pending { h(1) } else { h(2) };
            let ready = retained_preflight(Err(io::ErrorKind::WouldBlock.into()), true, || {
                source_available(source, h(3), || Ok(()), |_| Err(io::ErrorKind::WouldBlock.into()))
            })?;
            Ok(ready.then_some(source))
        })
        .unwrap();
        assert_eq!(seen, [Lane::Signed, Lane::Pending]);
        assert_eq!(retained, None);
        assert_eq!(next, Lane::Pending);
    }

    #[test]
    fn only_a_pre_callback_wait_on_the_same_candidate_can_yield() {
        use std::cell::Cell;
        let calls = Cell::new(0);
        let result = source_available(
            h(1),
            h(3),
            || {
                calls.set(calls.get() + 1);
                if calls.get() == 1 { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }
            },
            |_| Err(io::ErrorKind::WouldBlock.into()),
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(calls.get(), 2);
        let late = source_available(
            h(1),
            h(3),
            || Ok(()),
            |visit| {
                visit(Some(h(1)))?;
                Err(io::ErrorKind::WouldBlock.into())
            },
        );
        assert_eq!(late.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::PermissionDenied] {
            let error = source_available(h(1), h(3), || Ok(()), |_| Err(kind.into())).unwrap_err();
            assert_eq!(error.kind(), kind);
        }
        for blocks in [vec![], vec![None], vec![Some(h(2))], vec![Some(h(1)); 2]] {
            assert!(source_available(h(1), h(3), || Ok(()), |visit| blocks.into_iter().try_for_each(visit)).is_err());
        }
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
