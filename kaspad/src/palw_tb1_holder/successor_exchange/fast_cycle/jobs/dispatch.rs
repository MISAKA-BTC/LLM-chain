//! Scheduling hints only. Admission, signatures and spending authority remain
//! in the caller, which reads the selected window again on every turn.
use std::{collections::BTreeSet, io, ops::Range};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) enum Lane {
    #[default]
    Pending,
    Signed,
}

impl Lane {
    fn other(self) -> Self {
        match self {
            Self::Pending => Self::Signed,
            Self::Signed => Self::Pending,
        }
    }
}

/// Rotate before the first probe, even if it cannot finish. Never turn an
/// error into permission to try a different signature in this publication.
pub(super) fn retained<T>(next: &mut Lane, allow_new: bool, mut probe: impl FnMut(Lane) -> io::Result<Option<T>>) -> io::Result<Option<T>> {
    // A durable reservation is not yet an owner-signed payload. When
    // archival admission pauses, drain only already signed work.
    if !allow_new {
        return probe(Lane::Signed);
    }
    let first = *next;
    *next = first.other();
    match probe(first)? {
        Some(item) => Ok(Some(item)),
        None => probe(first.other()),
    }
}

pub(super) fn rotate(window: Range<u64>, cursor: u64) -> [Range<u64>; 2] {
    let start = if window.contains(&cursor) { cursor } else { window.start };
    [start..window.end, window.start..start]
}

pub(super) fn pending_pass(pending: &BTreeSet<u64>, window: Range<u64>, cursor: u64) -> Vec<u64> {
    rotate(window, cursor).into_iter().flat_map(|range| pending.range(range).copied()).take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_intake_drains_signed_work_without_consuming_pending_turn() {
        for first in [Lane::Pending, Lane::Signed] {
            let mut next = first;
            for result in [None, Some(1)] {
                assert_eq!(retained(&mut next, false, |lane| {
                    assert_eq!(lane, Lane::Signed);
                    Ok(result)
                }).unwrap(), result);
                assert_eq!(next, first);
            }
            assert_eq!(retained(&mut next, true, |lane| Ok(Some(lane))).unwrap(), Some(first));
        }
    }

    #[test]
    fn a_blocked_intent_cannot_keep_signed_work_out_of_every_pass() {
        let mut next = Lane::default();
        let mut seen = Vec::new();
        for turn in 0..8 {
            let result = retained(&mut next, true, |lane| {
                seen.push(lane);
                match lane {
                    Lane::Pending => Err(io::ErrorKind::WouldBlock.into()),
                    Lane::Signed => Ok(Some(17)),
                }
            });
            if turn % 2 == 0 {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            } else {
                assert_eq!(result.unwrap(), Some(17));
            }
        }
        assert_eq!(seen, [Lane::Pending, Lane::Signed].repeat(4));
    }

    #[test]
    fn failed_read_never_falls_through_to_a_signature_in_the_same_pass() {
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::PermissionDenied, io::ErrorKind::WouldBlock] {
            for first in [Lane::Signed, Lane::Pending] {
                let mut next = first;
                let result = retained::<()>(&mut next, true, |lane| {
                    assert_eq!(lane, first);
                    Err(kind.into())
                });
                assert_eq!(result.unwrap_err().kind(), kind);
                assert_eq!(next, first.other());
            }
        }
    }

    #[test]
    fn empty_lane_costs_one_probe_and_neither_busy_lane_monopolizes_delivery() {
        let mut next = Lane::default();
        let mut delivered = vec![];
        for _ in 0..10 {
            delivered.push(retained(&mut next, true, |lane| Ok(Some(lane))).unwrap().unwrap());
        }
        assert_eq!(delivered, [Lane::Pending, Lane::Signed].repeat(5));
        let mut calls = 0;
        let chosen = retained(&mut next, true, |lane| {
            calls += 1;
            Ok((lane == Lane::Signed).then_some(4))
        })
        .unwrap();
        assert_eq!((chosen, calls), (Some(4), 2));
        assert_eq!(retained::<()>(&mut next, true, |_| Ok(None)).unwrap(), None);
    }

    #[test]
    fn bounded_pending_pass_resumes_on_rollback_without_touching_old_intents() {
        let set: BTreeSet<_> = (0..200).collect();
        let mut cursor = 0;
        let mut seen = BTreeSet::new();
        for _ in 0..8 {
            let batch = pending_pass(&set, 100..164, cursor);
            assert_eq!(batch.len(), 8);
            cursor = batch.last().unwrap() + 1;
            seen.extend(batch);
        }
        assert_eq!(seen, (100..164).collect());
        assert_eq!(pending_pass(&set, 7..10, cursor), [7, 8, 9]);
        assert_eq!(pending_pass(&set, 7..10, 9), [9, 7, 8]);
        assert!(pending_pass(&set, 100..100, 9).is_empty());
        assert_eq!(set.len(), 200);
    }
}
