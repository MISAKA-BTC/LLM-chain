//! The versioned native writer is the only constructor of this archive
//! request. The DB reader supplies the same retained owners it used for
//! Full validation. No status bit, second wire tag or unmetered delta copy
//! can stand in for those owners.
use super::*;
use crate::palw_native_resource_v1::{NativeDemandLeaseV1, NativeStateDeltaV1};

type Original = (NativeAcceptedCaseCarriageV2, NativeStateDeltaV1);

struct Originals {
    records: Vec<Original>,
    _index: NativeDemandLeaseV1,
}

pub struct NativeAssignmentFullHistoryV2<'a> {
    history: &'a History<'a>,
    closure: &'a record::Closure,
    posted: &'a [record::Posted],
    parent: BlockHash,
    root: Hash64,
    loaded: Option<Originals>,
}

impl<'a> History<'a> {
    /// A closure is not recoverable from an empty receipt list. The caller
    /// must have the original closed inventory and the fixed payment slots.
    pub(in super::super) fn full_archive(
        &'a self,
        selected: &PalwChainStateV2,
        closure: &'a record::Closure,
        posted: &'a [record::Posted],
    ) -> Option<NativeAssignmentFullHistoryV2<'a>> {
        if posted.len() > closure.capacity()
            || closure.head.assignment != self.open.assignment
            || closure.close != self.close
            || !ordered(closure.head.assignment, closure.close, posted)
        {
            return None;
        }
        Some(NativeAssignmentFullHistoryV2 {
            history: self,
            closure,
            posted,
            parent: selected.last_point()?.block,
            root: selected.state_root(),
            loaded: None,
        })
    }
}

fn ordered(id: AssignmentId, close: AcceptedMaterial, posted: &[record::Posted]) -> bool {
    let mut prior = close.origin;
    let mut end = 0;
    for payment in posted {
        let b = payment.boundary;
        if b.canonical_bytes().is_err()
            || b.assignment != id
            || payment.slot.assignment != id
            || payment.slot.close != close
            || payment.slot.origin != b.origin
            || b.origin.event_ordinal != 0
            || !precedes(prior, b.origin)
            || payment.interval.is_empty()
            || usize::try_from(b.before_delta_end).ok() != Some(payment.interval.start)
            || (prior.accepting_block == b.origin.accepting_block && payment.interval.start < end)
        {
            return false;
        }
        prior = b.origin;
        end = payment.interval.end;
    }
    true
}

impl NativeAssignmentFullHistoryV2<'_> {
    fn selected(&self, parent: BlockHash, selected: &PalwChainStateV2) -> bool {
        self.parent == parent && selected.last_point().is_some_and(|p| p.block == parent) && selected.state_root() == self.root
    }

    /// The processor also subtracts its currently retained workspace.
    /// The original custody and physical caps cannot be raised by it.
    pub fn archive_limits_v2(&self, parent: BlockHash, selected: &PalwChainStateV2) -> Option<(u64, u64)> {
        if self.loaded.is_some() || !self.selected(parent, selected) {
            return None;
        }
        let open = self.history.open;
        let heap =
            open.custody.heap_bytes.min(open.assignment_policy.max_heap_bytes).min(open.native_preimages.physical.max_heap_bytes);
        let work = open.custody.replay_work.min(open.assignment_policy.max_replay_work);
        [heap, work].iter().all(|n| *n != 0 && *n != u64::MAX).then_some((heap, work))
    }

    pub fn boundaries_v2(&self) -> impl ExactSizeIterator<Item = AssignmentControlBoundaryV2> + '_ {
        self.posted.iter().map(|entry| entry.boundary)
    }

    fn reopen<'a>(&'a self, selected: &PalwChainStateV2, originals: &'a [Original]) -> Option<record::Recovered<'a>> {
        if originals.len() != self.posted.len() {
            return None;
        }
        let mut slots = self.posted.iter().zip(originals);
        let recovered = self.history.recover(selected, self.closure, |origin| {
            let (original, (carrier, delta)) = slots.next()?;
            (original.boundary.origin == origin && carrier.origin() == origin).then_some(record::Spend { carrier, delta, original })
        })?;
        (slots.next().is_none() && recovered.pending.checked_add(originals.len())? == self.closure.capacity()).then_some(recovered)
    }

    /// Installation is all-or-nothing. Even a fully paid inventory must
    /// still recover its last payment and the exact selected prefix.
    pub fn install_native_originals_v2(
        &mut self,
        parent: BlockHash,
        selected: &PalwChainStateV2,
        records: Vec<(NativeAcceptedCaseCarriageV2, NativeStateDeltaV1)>,
        index: NativeDemandLeaseV1,
    ) -> Option<usize> {
        if self.loaded.is_some() || !self.selected(parent, selected) {
            return None;
        }
        let pending = self.reopen(selected, &records)?.pending;
        self.loaded = Some(Originals { records, _index: index });
        Some(pending)
    }

    pub(in super::super) fn retained(&self, selected: &PalwChainStateV2) -> Option<record::Recovered<'_>> {
        if !self.selected(self.parent, selected) {
            return None;
        }
        self.reopen(selected, &self.loaded.as_ref()?.records)
    }
}
