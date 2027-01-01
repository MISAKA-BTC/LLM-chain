//! The versioned native writer is the only constructor of this archive
//! request. The DB reader supplies the same retained owners it used for
//! Full validation. No status bit, second wire tag or unmetered delta copy
//! can stand in for those owners.
use super::*;
use crate::palw_native_resource_v1::{
    NativeDecodeErrorV1, NativeDemandLeaseV1, NativeStateDeltaV1, reserve_native_pending_requests_v1,
};
use misaka_palw_positive_contract::rows::AcceptedOrigin;

pub(super) struct Images {
    closure: record::Closure,
    posted: Vec<record::Posted>,
    heap: u64,
    work: u64,
    _lease: NativeDemandLeaseV1,
}

type Original = (NativeAcceptedCaseCarriageV2, NativeStateDeltaV1);

struct Originals {
    records: Vec<Original>,
    _index: NativeDemandLeaseV1,
}

pub struct NativeAssignmentFullHistoryV2<'a> {
    history: History<'a>,
    images: Option<Images>,
    parent: BlockHash,
    root: Hash64,
    loaded: Option<Originals>,
}

impl<'a> History<'a> {
    /// Only the authenticated history at the original close can request
    /// a projection. No completed payment list is needed at restart.
    pub(in super::super) fn full_archive(self, selected: &PalwChainStateV2) -> Option<NativeAssignmentFullHistoryV2<'a>> {
        Some(NativeAssignmentFullHistoryV2 {
            history: self,
            images: None,
            parent: selected.last_point()?.block,
            root: selected.state_root(),
            loaded: None,
        })
    }
}

pub(super) fn follows(id: AssignmentId, close: AcceptedMaterial, previous: Option<&record::Posted>, payment: &record::Posted) -> bool {
    let prior = previous.map_or(close.origin, |p| p.boundary.origin);
    let b = payment.boundary;
    b.canonical_bytes().is_ok()
        && b.assignment == id
        && payment.slot.assignment == id
        && payment.slot.close == close
        && payment.slot.origin == b.origin
        && b.origin.event_ordinal == 0
        && precedes(prior, b.origin)
        && !payment.interval.is_empty()
        && usize::try_from(b.before_delta_end).ok() == Some(payment.interval.start)
        && previous.is_none_or(|p| prior.accepting_block != b.origin.accepting_block || payment.interval.start >= p.interval.end)
}

fn ordered(id: AssignmentId, close: AcceptedMaterial, posted: &[record::Posted]) -> bool {
    let mut previous = None;
    for payment in posted {
        if !follows(id, close, previous, payment) {
            return false;
        }
        previous = Some(payment);
    }
    true
}

impl<'history> NativeAssignmentFullHistoryV2<'history> {
    pub(super) fn replay_history(&self) -> &History<'history> {
        &self.history
    }

    /// Rebind to a requested selection without taking the last working
    /// projection or its retained leases away from the caller. Even an
    /// identical state root on another parent needs fresh originals.
    pub fn fresh_request_v2(&self, parent: BlockHash, selected: &PalwChainStateV2) -> Option<Self> {
        if selected.last_point()?.block != parent {
            return None;
        }
        let mut request = self.history.full_archive(selected)?;
        request.history.phase.crossing = None;
        Some(request)
    }

    /// Reopen the original cut before any database or IBD projection.
    /// A failed read leaves an unbound request, never a monetary capability.
    pub fn bind_retention_clock_v2(&mut self, parent: impl FnMut(BlockHash) -> Option<(BlockHash, u64, u64)>) -> Option<()> {
        if self.images.is_some() || self.loaded.is_some() || self.history.phase.crossing.is_some() {
            return None;
        }
        let mut history = self.history;
        let rooted = PositiveRowsV2::new(history.prefix).assignment(history.open.assignment).ok()?;
        let at =
            rooted.assignment.source_consent.budget.retention_until.checked_sub(history.open.assignment_policy.check_window_daa)?;
        if at <= history.open.origin.accepted_daa {
            return None;
        }
        history.phase.crossing =
            Some(metadata::selection::Crossing::trace(history.phase.close.origin, history.prefix.last_point()?, at, parent)?);
        // close_record derives the entire window from the liability horizon
        // and rechecks the crossing against it, including every actual receipt.
        let closure = history.close_record()?;
        let required = u64::try_from(borsh::object_length(&closure).ok()?).ok()?.checked_add(closure.posted_reservation()?)?;
        if required > history.phase.reserved {
            return None;
        }
        self.history = history;
        Some(())
    }

    /// A closure without a single payment still has to be a selected
    /// ancestor. The stored key cannot establish that ancestry.
    pub fn native_closing_point_v2(&self) -> (BlockHash, AcceptedOrigin) {
        (self.history.phase.context.block, self.history.phase.close.origin)
    }

    fn selected(&self, parent: BlockHash, selected: &PalwChainStateV2) -> bool {
        self.parent == parent && selected.last_point().is_some_and(|p| p.block == parent) && selected.state_root() == self.root
    }

    /// The processor also subtracts its currently retained workspace.
    /// The original custody and physical caps cannot be raised by it.
    pub fn archive_limits_v2(&self, parent: BlockHash, selected: &PalwChainStateV2) -> Option<(u64, u64)> {
        if self.loaded.is_some() || !self.selected(parent, selected) {
            return None;
        }
        self.history.open.terminal_image_caps()
    }

    // A projection is DATA only. It cannot be consumed until native
    // acceptance, inputs, Full validation and the selected delta have all
    // been reopened by install_native_originals_v2.
    fn project(
        &mut self,
        parent: BlockHash,
        selected: &PalwChainStateV2,
        (reserved, heap, work): (u64, u64, u64),
        executed_count: Option<usize>,
        mut next: impl FnMut(Digest, &Account<'_>, batch::Full, u64, &mut u64) -> Option<record::Posted>,
    ) -> Result<(u64, u64), NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1 as E;
        let (heap_cap, work_cap) = self.archive_limits_v2(parent, selected).ok_or(E::Decode("terminal projection scope"))?;
        if self.images.is_some()
            || self.history.phase.crossing.is_none()
            || heap == 0
            || work == 0
            || reserved == 0
            || reserved == u64::MAX
            || self.native_terminal_headroom_v2().is_none_or(|cap| reserved > cap)
        {
            return Err(E::Decode("terminal projection lacks original capacity"));
        }
        let mut resource = None;
        let prepared = self.history.with_inventory(selected, Request::Restore, |closed, completed, _, frozen, closure| {
            if executed_count.is_some_and(|n| n != completed.len()) {
                return None;
            }
            let extent = u64::try_from(borsh::object_length(&closure).ok()?).ok()?.checked_add(closure.posted_reservation()?)?;
            let mut left = work.min(work_cap).checked_sub(extent)?;
            let bytes = closure.projection_heap()?;
            if extent > reserved || bytes > heap.min(heap_cap) || completed.len() > closure.capacity() {
                return None;
            }
            let lease = match reserve_native_pending_requests_v1(bytes) {
                Ok(value) => value?,
                Err(error) => {
                    resource = Some(error);
                    return None;
                }
            };
            let progress = frozen.reopen(closed.accounts, completed, None, &selected.kernel_route_state_v1()?.aux)?;
            let mut posted = Vec::new();
            posted.try_reserve_exact(completed.len()).ok()?;
            if posted.capacity() > completed.len() || progress.completed.len() != completed.len() {
                return None;
            }
            for slot in progress.completed {
                let account = closed.accounts.iter().find(|a| a.original == slot.original && a.current == slot.input)?;
                let size = closure.extent(&slot)?;
                let payment = next(closure.head.last_frame, account, slot, size, &mut left)?;
                if !closure.fits(&payment) {
                    return None;
                }
                posted.push(payment);
            }
            if !ordered(self.history.open.assignment, self.history.phase.close, &posted) {
                return None;
            }
            lease.materialized_v1();
            Some(Images { closure, posted, heap: bytes, work: work.min(work_cap) - left, _lease: lease })
        });
        if let Some(e) = resource {
            return Err(E::Resource(e));
        }
        let images = prepared.ok_or(E::Decode("terminal originals or projection budget unavailable"))?;
        let cost = (images.heap, images.work);
        self.images = Some(images);
        Ok(cost)
    }

    /// Never parse the persisted variable-length arrays. The reader
    /// returns only a fixed header at each independently selected key.
    pub fn project_stored_v2(
        &mut self,
        parent: BlockHash,
        selected: &PalwChainStateV2,
        limits: (u64, u64, u64),
        mut read: impl FnMut(Digest, AcceptedOrigin, u64) -> Option<(AssignmentControlBoundaryV2, u64)>,
    ) -> Result<(u64, u64), NativeDecodeErrorV1<&'static str>> {
        self.project(parent, selected, limits, None, |head, _, slot, size, _| {
            let (boundary, end) = read(head, slot.origin, size)?;
            record::Posted::from_checkpoint(slot, boundary, end)
        })
    }

    /// Forward imports derive the checkpoint directly from the first
    /// matching native debit and its executed transaction owner.
    pub fn project_executed_v2<'d>(
        &mut self,
        parent: BlockHash,
        selected: &PalwChainStateV2,
        limits: (u64, u64, u64),
        mut originals: impl ExactSizeIterator<Item = (&'d NativeAcceptedCaseCarriageV2, &'d PalwStateDeltaV2)>,
    ) -> Result<(u64, u64), NativeDecodeErrorV1<&'static str>> {
        let result = self.project(parent, selected, limits, Some(originals.len()), |_, account, slot, _, left| {
            let (carrier, delta) = originals.next()?;
            let bytes = u64::try_from(borsh::object_length(delta).ok()?).ok()?;
            *left = left.checked_sub(bytes.checked_mul(3)?)?;
            record::Posted::from_accepted(slot, account, carrier, delta)
        })?;
        if originals.len() != 0 {
            self.images = None;
            return Err(NativeDecodeErrorV1::Decode("extra executed debit"));
        }
        Ok(result)
    }

    /// An independent, finite terminal reservation must also fit the
    /// original physical profile after the ordinary journal allocation.
    /// Spare capacity is only an upper bound, never a grant of storage.
    pub fn native_terminal_headroom_v2(&self) -> Option<u64> {
        // first_archive validated the full signed inventory, including
        // unfilled slots. Only the dedicated reservation is available.
        Some(self.history.phase.reserved)
    }

    /// The writer's closure occupies the first position. Its inventory
    /// already contains one frozen record for each original A, C and J.
    /// Full debits follow in actual acceptance order.
    pub fn native_posted_reservation_v2(&self) -> Option<(usize, u64)> {
        let closure = &self.images.as_ref()?.closure;
        Some((closure.capacity(), closure.posted_reservation()?))
    }

    pub fn native_slot_count_v2(&self) -> usize {
        self.images.as_ref().map_or(0, |i| 1 + i.posted.len())
    }

    pub fn native_slot_location_v2(&self, index: usize) -> Option<(Digest, misaka_palw_positive_contract::rows::AcceptedOrigin)> {
        let images = self.images.as_ref()?;
        let at = if index == 0 { images.closure.close.origin } else { images.posted.get(index - 1)?.boundary.origin };
        Some((images.closure.head.last_frame, at))
    }

    pub fn write_native_slot_v2<W: std::io::Write>(&self, index: usize, writer: &mut W) -> std::io::Result<()> {
        let images = self.images.as_ref().ok_or_else(|| std::io::Error::other("missing terminal projection"))?;
        if index == 0 {
            borsh::to_writer(writer, &images.closure)
        } else {
            let posted = images.posted.get(index - 1).ok_or_else(|| std::io::Error::other("missing fixed debit slot"))?;
            borsh::to_writer(writer, posted)
        }
    }

    pub fn ready_to_stage_v2(&self, parent: BlockHash, selected: &PalwChainStateV2) -> bool {
        self.loaded.is_some() && self.selected(parent, selected)
    }

    pub fn boundaries_v2(&self) -> impl ExactSizeIterator<Item = AssignmentControlBoundaryV2> + '_ {
        self.debit_boundaries_v2().map(|(boundary, _)| boundary)
    }

    /// The exclusive end comes from the frozen account's derived writes.
    /// A forward importer cannot pick a shorter interval to compare.
    pub fn debit_boundaries_v2(&self) -> impl ExactSizeIterator<Item = (AssignmentControlBoundaryV2, usize)> + '_ {
        self.images.as_ref().map_or(&[][..], |i| i.posted.as_slice()).iter().map(|entry| (entry.boundary, entry.interval.end))
    }

    fn reopen<'a>(&'a self, selected: &PalwChainStateV2, originals: &'a [Original]) -> Option<record::Recovered<'a>> {
        let images = self.images.as_ref()?;
        if originals.len() != images.posted.len() {
            return None;
        }
        let mut slots = images.posted.iter().zip(originals);
        let recovered = self.history.recover(selected, &images.closure, |origin| {
            let (original, (carrier, delta)) = slots.next()?;
            (original.boundary.origin == origin && carrier.origin() == origin).then_some(record::Spend { carrier, delta, original })
        })?;
        (slots.next().is_none() && recovered.pending_after(originals.len())? == recovered.pending).then_some(recovered)
    }

    /// Installation is all-or-nothing. Even a fully paid inventory must
    /// still recover its last payment and the exact selected prefix.
    #[allow(clippy::too_many_arguments)]
    pub fn install_native_originals_v2(
        &mut self,
        parent: BlockHash,
        selected: &PalwChainStateV2,
        records: Vec<(NativeAcceptedCaseCarriageV2, NativeStateDeltaV1)>,
        index: NativeDemandLeaseV1,
        params: &PalwStateParamsV2,
        rules_at: impl Fn(u64) -> PalwOrderedReplayRulesV1,
        heap: u64,
    ) -> Result<usize, PalwStateV2Error> {
        let missing = || refused("terminal originals differ from the selected closure");
        if self.loaded.is_some() || !self.selected(parent, selected) {
            return Err(missing());
        }
        let saved = self.reopen(selected, &records).ok_or_else(missing)?;
        // Use the exact pre-event image for each transaction. In particular,
        // a later payment may follow unrelated writes in the same block.
        // Drop the trial owner on every exit, including a late undo failure.
        let extras = PalwTransitionExtrasV1::default();
        for (i, spend) in saved.spends.iter().enumerate() {
            let rules = rules_at(spend.delta.point.daa_score);
            let mut builder = replay_builder(spend, params, rules, &extras, heap)?;
            self.redo_payment(&mut builder, &saved, i)?;
        }
        let pending = saved.pending;
        drop(saved);
        self.loaded = Some(Originals { records, _index: index });
        Ok(pending)
    }

    pub(super) fn retained(&self, selected: &PalwChainStateV2) -> Option<(&History<'_>, record::Recovered<'_>)> {
        if !self.selected(self.parent, selected) {
            return None;
        }
        Some((&self.history, self.reopen(selected, &self.loaded.as_ref()?.records)?))
    }
}

// The first state and both writer checkpoints can coexist with the
// retained prefixes. The original native replay quote covers two state
// generations and the complete delta. Keep two such quotes for both
// directions, reusing the scratch allowance only after dropping a slot.
pub(super) fn replay_builder<'a>(
    spend: &record::Spend<'_>,
    params: &'a PalwStateParamsV2,
    rules: PalwOrderedReplayRulesV1,
    extras: &'a PalwTransitionExtrasV1,
    heap: u64,
) -> Result<TransitionBuilder<'a>, PalwStateV2Error> {
    use crate::palw_native_resource_v1::{NativeTransitionReservationV1, native_delta_replay_requests_v1};
    let prefix = spend.carrier.prefix_state().map_err(refused)?;
    let quote = native_delta_replay_requests_v1(prefix, spend.delta).map_err(PalwStateV2Error::NativeResource)?;
    if quote == 0 || quote > heap / 2 {
        return Err(PalwStateV2Error::NativeResource(
            crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<PalwChainStateV2>(
                "full debit replay",
                "terminal redo and undo exceed the remaining archive heap",
            ),
        ));
    }
    let (copy, owner) =
        NativeTransitionReservationV1::copy_parent_with_pending_owner_v1(prefix).map_err(PalwStateV2Error::NativeResource)?;
    Ok(TransitionBuilder::from_native_parts_v1(
        copy,
        owner,
        params,
        rules.unavailable_abstains,
        rules.capability_bound,
        rules.uncertified_weightless,
        rules.da_court,
        extras,
    ))
}
