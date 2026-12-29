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
            || posted.iter().any(|entry| !closure.fits(entry))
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

    /// An independent, finite terminal reservation must also fit the
    /// original physical profile after the ordinary journal allocation.
    /// Spare capacity is only an upper bound, never a grant of storage.
    pub fn native_terminal_headroom_v2(&self) -> Option<u64> {
        let open = self.history.open;
        let policy = &open.assignment_policy;
        let physical = &open.native_preimages.physical;
        let retained = physical.max_retained_bytes.min(policy.max_retained_bytes).checked_sub(open.custody.retained_bytes)?;
        let replay = physical.max_replay_bytes.min(policy.max_replay_bytes).checked_sub(open.custody.replay_bytes)?;
        Some(retained.min(replay))
    }

    /// The writer's closure occupies the first position. Its inventory
    /// already contains one frozen record for each original A, C and J.
    /// Full debits follow in actual acceptance order.
    pub fn native_posted_reservation_v2(&self) -> Option<(usize, u64)> {
        Some((self.closure.capacity(), self.closure.posted_reservation()?))
    }

    pub fn native_slot_count_v2(&self) -> usize {
        1 + self.posted.len()
    }

    pub fn native_slot_location_v2(&self, index: usize) -> Option<(Digest, misaka_palw_positive_contract::rows::AcceptedOrigin)> {
        let at = if index == 0 { self.closure.close.origin } else { self.posted.get(index - 1)?.boundary.origin };
        Some((self.closure.head.last_frame, at))
    }

    pub fn write_native_slot_v2<W: std::io::Write>(&self, index: usize, writer: &mut W) -> std::io::Result<()> {
        if index == 0 {
            borsh::to_writer(writer, self.closure)
        } else {
            let posted = self.posted.get(index - 1).ok_or_else(|| std::io::Error::other("missing fixed debit slot"))?;
            borsh::to_writer(writer, posted)
        }
    }

    pub fn ready_to_stage_v2(&self, parent: BlockHash, selected: &PalwChainStateV2) -> bool {
        self.loaded.is_some() && self.selected(parent, selected)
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
