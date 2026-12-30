//! The two separately reserved records have different lifetimes. Freeze
//! the complete inventory once, in original account order. The subsequent
//! spends have their own accepted order and therefore their own ordinals.
//! Neither these projections nor archived bytes authorize a new Open.
use super::*;
use crate::palw_state_v2::positive_assignment_case::{CaseServicesV2, source::source_material};
use misaka_palw_positive_contract::{
    assignment::rows::{AssignmentJournalHeadRow, AssignmentUseRow},
    rows::{AcceptedOrigin, JournalHeadRow},
};

#[derive(Debug, PartialEq, Eq, borsh::BorshSerialize)]
struct Slot {
    purpose: Purpose,
    contract: Digest,
    original: NativeOutpoint,
    input: NativeOutpoint,
    owner: PrincipalId,
    refund: Digest,
    reservation: AcceptedMaterial,
    liability: AcceptedMaterial,
    before: [BalanceLeg; 4],
    after: [BalanceLeg; 4],
    // Preserve even already paid units so a new identifier or reordered
    // admission cannot revive one after detach and replacement.
    services: Vec<(Unit, bool)>,
    unprovided: Option<metadata::RetentionFailure>,
    payment: Payment,
    posted_bytes: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Case {
    pub used: AssignmentUseRow,
    pub head: JournalHeadRow,
    pub services: CaseServicesV2,
    pub worker: Option<AssignmentAuthorizedDueV2>,
}

#[derive(Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub(in super::super) struct Closure {
    pub(super) open: AcceptedMaterial,
    pub(super) head: AssignmentJournalHeadRow,
    pub(super) case: Option<Case>,
    pub(super) close: AcceptedMaterial,
    pub(super) window: Window,
    pub(super) outcome: Outcome,
    slots: Vec<Slot>,
}

/// The original native checkpoint and the monetary slot are captured
/// together. The boundary is local DATA, never decoded as an r1 event.
pub(in super::super) struct Posted {
    pub(super) slot: batch::Full,
    pub(super) boundary: AssignmentControlBoundaryV2,
    pub(super) interval: std::ops::Range<usize>,
}

// Local, write-only images. They are compared with writer originals;
// no wire decoder or admission authority is added by this representation.
impl borsh::BorshSerialize for Outcome {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> std::io::Result<()> {
        let success = if let Self::Success(to) = self { Some(*to) } else { None };
        borsh::to_writer(writer, &(success, matches!(self, Self::Failure), matches!(self, Self::Inconclusive)))
    }
}

impl borsh::BorshSerialize for Case {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> std::io::Result<()> {
        let s = &self.services;
        let worker = self.worker.as_ref().map(|d| (d.source_leg, d.kind, d.party, d.recipient, d.amount, d.receipt));
        borsh::to_writer(
            writer,
            &(
                self.used,
                self.head,
                (s.earned, s.paid, s.unpaid, s.source_units, s.unfilled_units, s.attempts),
                (s.checked_relations, s.record_bytes, s.unresolved_admission, s.unresolved_record_bytes, s.unresolved_relations),
                (s.released_capital, s.liability, s.finish),
                worker,
            ),
        )
    }
}

impl borsh::BorshSerialize for Posted {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> std::io::Result<()> {
        let end = u64::try_from(self.interval.end).map_err(|_| std::io::Error::other("terminal debit extent"))?;
        if self.interval.is_empty() || usize::try_from(self.boundary.before_delta_end).ok() != Some(self.interval.start) {
            return Err(std::io::Error::other("terminal debit checkpoint"));
        }
        borsh::to_writer(writer, &(self.boundary, end, &self.slot))
    }
}

impl Posted {
    // One marker per line, an additional receipt write for each C
    // service, then exactly one funding row. Determine the interval
    // before changing anything and use it for live, cold and IBD reads.
    fn planned(slot: batch::Full, boundary: AssignmentControlBoundaryV2) -> Option<Self> {
        let start = usize::try_from(boundary.before_delta_end).ok()?;
        let responses = slot.lines.iter().filter(|l| slot.purpose == Purpose::CaseC && l.service.is_some()).count();
        let end = start.checked_add(slot.lines.len())?.checked_add(responses)?.checked_add(1)?;
        if slot.lines.is_empty()
            || boundary.assignment != slot.assignment
            || boundary.origin != slot.origin
            || boundary.origin.event_ordinal != 0
            || boundary.canonical_bytes().is_err()
        {
            return None;
        }
        Some(Self { slot, boundary, interval: start..end })
    }

    pub(super) fn from_live_prefix(
        slot: batch::Full,
        boundary: AssignmentControlBoundaryV2,
        root: Hash64,
        first: usize,
    ) -> Option<Self> {
        if !starts_at(&boundary, root, first) {
            return None;
        }
        Self::planned(slot, boundary)
    }

    /// The paid account, order, outputs and once subjects are derived
    /// again. Only the fixed checkpoint is taken from local storage.
    pub(super) fn from_checkpoint(slot: batch::Full, boundary: AssignmentControlBoundaryV2, end: u64) -> Option<Self> {
        let image = Self::planned(slot, boundary)?;
        (image.interval.end == usize::try_from(end).ok()?).then_some(image)
    }

    /// A forward import has the executed prefix and accepting block. It
    /// needs neither a preexisting local record nor a peer-supplied offset.
    pub(super) fn from_accepted(
        slot: batch::Full,
        account: &Account<'_>,
        carrier: &NativeAcceptedCaseCarriageV2,
        delta: &PalwStateDeltaV2,
    ) -> Option<Self> {
        if carrier.origin() != slot.origin || account.current != slot.input || account.original != slot.original {
            return None;
        }
        let prefix = carrier.prefix_state().ok()?;
        let changes = account.changes(prefix, &slot)?;
        let range = changes.locate(&slot, delta)?;
        let boundary = AssignmentControlBoundaryV2::from_actual_data_v2(
            slot.assignment,
            slot.origin,
            carrier.selected_parent(),
            prefix.state_root(),
            range.start,
            carrier.entries(),
            carrier.fee(),
        )
        .ok()?;
        boundary.check_populated_data(carrier.transaction(), carrier.entries(), carrier.fee()).ok()?;
        Self::from_checkpoint(slot, boundary, u64::try_from(range.end).ok()?)
    }
}

/// Borrow the selected block's native delta for replay. No copied ledger,
/// new wire field or alternate journal is accepted for these writes.
pub(in super::super) struct Spend<'a> {
    pub carrier: &'a NativeAcceptedCaseCarriageV2,
    pub delta: &'a PalwStateDeltaV2,
    pub(super) original: &'a Posted,
}

impl Spend<'_> {
    pub(super) fn check(&self, expected: &batch::Full, interval: &std::ops::Range<usize>) -> Option<()> {
        let posted = self.original;
        let carrier = self.carrier;
        let b = posted.boundary;
        if &posted.slot != expected
            || &posted.interval != interval
            || b.canonical_bytes().is_err()
            || b.assignment != expected.assignment
            || b.origin != expected.origin
            || b.origin != carrier.origin()
            || b.selected_parent.0 != carrier.selected_parent().as_bytes()
            || b.pre_event_root.0 != carrier.prefix_state().ok()?.state_root().as_bytes()
            || usize::try_from(b.before_delta_end).ok()? != interval.start
        {
            return None;
        }
        b.check_populated_data(carrier.transaction(), carrier.entries(), carrier.fee()).ok()
    }
}

// A completed cursor holds its one terminal material in the same
// persisted row that zeroes the original balance. A pending cursor may
// already have an earlier *partial* material. Never count it as a Full.
pub(super) fn paid_origin(account: &Account<'_>, before: NativeRowBody, after: NativeRowBody) -> Option<Option<AcceptedOrigin>> {
    if before == after {
        return Some(None);
    }
    let material = match &after {
        NativeRowBody::AssignmentFunding(row) => row.last_settlement?,
        NativeRowBody::Funding(row) => row.last_settlement?,
        NativeRowBody::AssignmentProverFunding(row) => row.last_settlement?,
        _ => return None,
    };
    if material != source_material(material.origin).ok()?
        || !precedes(account.close.origin, material.origin)
        || after != account.settled_body(before, material)?
    {
        return None;
    }
    Some(Some(material.origin))
}

// Enumerate only the frozen inventory. This index is reconstructed from
// the selected balance rows, not a list of completions supplied by a peer.
// The existing selected-carriage owner must still supply all originals.
pub(super) fn payments(
    accounts: &[Account<'_>],
    prefix: &PalwChainStateV2,
    selected: &PalwChainStateV2,
) -> Option<Vec<(NativeOutpoint, AcceptedOrigin)>> {
    let before = PositiveRowsV2::new(prefix);
    let after = PositiveRowsV2::new(selected);
    let mut result = Vec::new();
    result.try_reserve_exact(accounts.len()).ok()?;
    for account in accounts {
        let key = account.original(prefix)?;
        let old = before.read(key).ok()??.body;
        let new = after.read(key).ok()??.body;
        if let Some(origin) = paid_origin(account, old, new)? {
            result.push((account.original, origin));
        }
    }
    selected_order(&mut result)?;
    Some(result)
}

fn selected_order(result: &mut [(NativeOutpoint, AcceptedOrigin)]) -> Option<()> {
    result.sort_unstable_by_key(|(_, at)| (at.accepted_blue_score, at.accepted_tx_ordinal));
    result.windows(2).all(|pair| precedes(pair[0].1, pair[1].1)).then_some(())
}

/// Recovering a cold prefix and advancing a live prefix have the same
/// verification path. The lookup supplies data only. No verdict from the
/// store or externally supplied interval is consumed.
pub(super) enum Source<'archive, 'view> {
    Cached(&'view [Spend<'archive>]),
    Read { records: &'view mut Vec<Spend<'archive>>, fetch: &'view mut dyn FnMut(AcceptedOrigin) -> Option<Spend<'archive>> },
}

impl<'archive, 'view> Source<'archive, 'view> {
    pub(super) fn open(self, completed: &[(NativeOutpoint, AcceptedOrigin)]) -> Option<&'view [Spend<'archive>]> {
        let records = match self {
            Self::Cached(records) => records,
            Self::Read { records, fetch } => {
                if !records.is_empty() {
                    return None;
                }
                records.try_reserve_exact(completed.len()).ok()?;
                for (_, origin) in completed {
                    records.push(fetch(*origin)?);
                }
                records.as_slice()
            }
        };
        (records.len() == completed.len() && records.iter().zip(completed).all(|(s, (_, at))| s.carrier.origin() == *at))
            .then_some(records)
    }
}

pub(in super::super) struct Recovered<'a> {
    pub(super) closure: Closure,
    pub(super) spends: Vec<Spend<'a>>,
    pub pending: usize,
}

fn starts_at(boundary: &AssignmentControlBoundaryV2, root: Hash64, first: usize) -> bool {
    boundary.pre_event_root.0 == root.as_bytes() && usize::try_from(boundary.before_delta_end).ok() == Some(first)
}

// A retained selection can have many full debits. Match the next
// forward position without using an arrival index or a caller ordinal.
pub(super) fn next_debit<'a>(
    boundaries: impl Iterator<Item = &'a AssignmentControlBoundaryV2>,
    root: Hash64,
    first: usize,
) -> Option<usize> {
    let mut matches = boundaries.enumerate().filter(|(_, boundary)| starts_at(boundary, root, first));
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

impl Recovered<'_> {
    pub(super) fn pending_after(&self, paid: usize) -> Option<usize> {
        let remaining = self.spends.len().checked_sub(paid)?;
        let pending = self.pending.checked_add(remaining)?;
        (paid.checked_add(pending)? == self.closure.capacity()).then_some(pending)
    }
}

pub(super) fn interval(
    delta: &PalwStateDeltaV2,
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
    range: std::ops::Range<usize>,
) -> Option<&[PalwDeltaEntryV2]> {
    if origin.event_ordinal != 0
        || origin.accepting_block.0 != delta.point.block.as_bytes()
        || origin.accepted_daa != delta.point.daa_score
        || origin.accepted_blue_score != delta.point.blue_score
        || range.is_empty()
    {
        return None;
    }
    delta.entries.get(range)
}

// A future spend has a fixed-size checkpoint and origin. The number
// of service lines and distinct returned legs is already fixed at close.
// Charge it even while the account is still pending. No candidate payment
// or future transaction is synthesized to obtain the bound.
pub(super) fn posted_extent(a: &Account<'_>, payment: &Payment, services: &[(Unit, bool)]) -> Option<u64> {
    use misaka_palw_positive_contract::assignment::control_material::ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2;
    let after = a.final_legs()?;
    let header = borsh::object_length(&(
        (a.assignment, a.purpose, a.contract, a.reservation, a.liability, a.legs, after),
        (a.close, a.original, a.current, a.close.origin, payment, 0u32),
    ))
    .ok()?;
    let mut bytes = header.checked_add(ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2)?.checked_add(std::mem::size_of::<u64>())?;
    // All once obligations have the same encoded extent, regardless
    // of the party's later ordinal or the accepted payment order.
    let line =
        borsh::object_length(&(PalwSettlementLegV1::AssignmentRefund, a.refund, a.owner, 0u64, None::<Unit>, 0u64, 0u64)).ok()?;
    let mut lines = a.legs.iter().zip(after).filter(|(old, new)| new.refunded > old.refunded).count();
    if after[0].paid > a.legs[0].paid {
        lines = lines.checked_add(1)?;
    }
    for (service, paid) in services {
        if !*paid {
            lines = lines.checked_add(1)?;
            bytes = bytes.checked_add(borsh::object_length(service).ok()?)?;
        }
    }
    if lines == 0 || lines > u32::MAX as usize {
        return None;
    }
    u32::try_from(bytes.checked_add(lines.checked_mul(line)?)?).ok().map(u64::from)
}

fn inventory(accounts: &[Account<'_>], frozen: &batch::Frozen, fixed: &metadata::Originals<'_>) -> Option<Vec<Slot>> {
    if accounts.is_empty() || accounts.len() != frozen.payments.len() || accounts.len() != frozen.issued.len() {
        return None;
    }
    let mut originals = fixed.entries.iter();
    let mut slots = Vec::new();
    slots.try_reserve_exact(accounts.len()).ok()?;
    for ((a, paid), payment) in accounts.iter().zip(&frozen.issued).zip(&frozen.payments) {
        let mut services = Vec::new();
        services.try_reserve_exact(a.service.len()).ok()?;
        services.extend(a.service.iter().map(|u| (*u, paid.contains(&(u.purpose, u.id.0)))));
        slots.push(Slot {
            purpose: a.purpose,
            contract: a.contract,
            original: a.original,
            input: a.current,
            owner: a.owner,
            refund: a.refund,
            reservation: a.reservation,
            liability: a.liability,
            before: a.legs,
            after: a.final_legs()?,
            posted_bytes: posted_extent(a, payment, &services)?,
            services,
            unprovided: match a.purpose {
                Purpose::CaseC => None,
                Purpose::PosterA | Purpose::ProverJoin => originals.next()?.retention_failure(a)?,
            },
            payment: payment.clone(),
        });
    }
    originals.next().is_none().then_some(slots)
}

impl Closure {
    pub(super) fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Check each independent payment slot, not just the sum. An unused
    /// Case or a small early J cannot subsidize an oversized later J.
    pub(super) fn check_terminal_plan(
        &self,
        plan: &crate::palw_positive_assignment_material_v2::AssignmentTerminalEstimateV2,
    ) -> Option<()> {
        if self.slots.is_empty()
            || self.slots.len() > plan.accounts as usize
            || u64::try_from(borsh::object_length(self).ok()?).ok()? > plan.closure_bytes
        {
            return None;
        }
        let mut joins = 0u32;
        for (i, slot) in self.slots.iter().enumerate() {
            let (bytes, units) = match (i, slot.purpose) {
                (0, Purpose::PosterA) => (plan.poster_bytes, 2),
                (1, Purpose::CaseC) if self.case.is_some() => (plan.case_bytes, plan.case_units),
                (_, Purpose::ProverJoin) if i > usize::from(self.case.is_some()) => {
                    joins = joins.checked_add(1)?;
                    (plan.join_bytes, 2)
                }
                _ => return None,
            };
            let available = match slot.purpose {
                Purpose::CaseC => slot.unprovided.is_none() && slot.services.len() <= units as usize,
                _ => slot.services.len().checked_add(usize::from(slot.unprovided.is_some()))? == units as usize,
            };
            if slot.posted_bytes > bytes || !available {
                return None;
            }
        }
        (joins <= plan.accounts.checked_sub(2)? && (self.case.is_none() || self.slots.len() >= 2)).then_some(())
    }

    pub(super) fn posted_reservation(&self) -> Option<u64> {
        self.slots.iter().try_fold(0u64, |sum, s| sum.checked_add(s.posted_bytes))
    }

    // The cold reader must quote actual vector capacities. The prospective
    // writer uses the same layout with the maximum contractual counts.
    pub(super) fn projection_base(slots: usize) -> Option<u64> {
        use std::mem::size_of;
        let bytes = slots.checked_mul(size_of::<Slot>())?.checked_add(size_of::<Self>())?.checked_add(size_of::<archive::Images>())?;
        u64::try_from(bytes).ok()
    }

    pub(super) fn projection_account(services: usize, capacity: usize, outputs: usize) -> Option<u64> {
        use std::mem::size_of;
        // Frozen::lines allocates one position per service and per
        // original leg even when the eventual payment has fewer lines.
        let lines = services.checked_add(4)?.checked_mul(size_of::<batch::Line>())?;
        let bytes = capacity
            .checked_mul(size_of::<(Unit, bool)>())?
            .checked_add(outputs.checked_mul(2)?.checked_mul(size_of::<(Digest, u64)>())?)?
            .checked_add(lines)?
            .checked_add(size_of::<Posted>())?
            .checked_add(size_of::<batch::Full>())?;
        u64::try_from(bytes).ok()
    }

    pub(super) fn projection_heap(&self) -> Option<u64> {
        let total = self.slots.iter().try_fold(Self::projection_base(self.slots.capacity())?, |bytes, s| {
            bytes.checked_add(Self::projection_account(s.services.len(), s.services.capacity(), s.payment.outputs.capacity())?)
        })?;
        usize::try_from(total).ok().map(|_| total)
    }

    pub(super) fn extent(&self, full: &batch::Full) -> Option<u64> {
        let slot = self.slots.iter().find(|s| s.original == full.original && s.input == full.input && s.purpose == full.purpose)?;
        (full.payment.outputs.capacity() <= slot.payment.outputs.capacity()
            && full.lines.capacity() <= slot.services.len().checked_add(slot.before.len())?)
        .then_some(slot.posted_bytes)
    }

    pub(super) fn fits(&self, posted: &Posted) -> bool {
        self.extent(&posted.slot)
            .is_some_and(|bytes| borsh::object_length(posted).ok().and_then(|n| u64::try_from(n).ok()) == Some(bytes))
    }

    pub(super) fn capture(
        open: AcceptedMaterial,
        head: AssignmentJournalHeadRow,
        case: Option<Case>,
        window: Window,
        accounts: &[Account<'_>],
        frozen: &batch::Frozen,
        fixed: &metadata::Originals<'_>,
    ) -> Option<Self> {
        let a = accounts.first()?;
        let close = a.close;
        let outcome = a.outcome;
        if a.assignment != head.assignment
            || !precedes(head.origin, close.origin)
            || close.origin.accepted_daa < window.refund_at
            || accounts.iter().any(|entry| entry.assignment != head.assignment || entry.close != close || entry.outcome != outcome)
            || case.as_ref().is_some_and(|c| {
                c.used.assignment != head.assignment || c.used.case != c.head.case || !precedes(c.head.history.origin, close.origin)
            })
        {
            return None;
        }
        Some(Self { open, head, case, close, window, outcome, slots: inventory(accounts, frozen, fixed)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
    use misaka_palw_positive_contract::rows::NativeHash64;

    #[test]
    fn maximum_terminal_plan_matches_literal_closure_and_full_serializers() {
        use misaka_palw_positive_contract::identity::{CaseId, ResultId};
        let (row, f, ..) = journal_fixture();
        let id = row.id();
        let pin = row.reservation;
        let origin = pin.origin;
        let d = pin.digest;
        let party = f.authorization.payer;
        let point = f.original_outpoint;
        let unit = Unit { account: point, purpose: 0, id: d, party, recipient: d, amount: 1, proof: pin, position: 1 };
        let legs = [f.worker, f.fee, f.capital, f.surplus];
        let plan = super::super::reservation::estimate(id, pin, 3, 3).unwrap();
        let slot = |purpose: Purpose, count: usize, expected: u64| {
            let poster = usize::from(purpose == Purpose::PosterA);
            let payment = Payment { outputs: vec![(d, 1); count + 1 + poster], burned: 0, returned: 1 };
            let obligation = PalwSettlementObligationV1::assignment_worker_v2(id, party);
            let line = batch::Line { obligation, service: None, ordinal: 0, amount: 1 };
            let mut lines = vec![line.clone(); 3 + poster];
            lines.extend(vec![batch::Line { service: Some(unit), ..line }; count]);
            let full = batch::Full {
                assignment: id,
                purpose,
                contract: d,
                reservation: pin,
                liability: pin,
                before: legs,
                after: legs,
                close: pin,
                original: point,
                input: point,
                origin,
                payment: payment.clone(),
                lines,
            };
            let boundary = AssignmentControlBoundaryV2 {
                version: 2,
                revision: 1,
                assignment: id,
                origin,
                selected_parent: origin.carrier_block,
                pre_event_root: d,
                before_delta_end: 3,
                populated_inputs: d,
                input_count: 1,
                fee: 1,
            };
            let posted = Posted { slot: full, boundary, interval: 3..9 };
            assert_eq!(borsh::object_length(&posted).unwrap() as u64, expected);
            Slot {
                purpose,
                contract: d,
                original: point,
                input: point,
                owner: party,
                refund: d,
                reservation: pin,
                liability: pin,
                before: legs,
                after: legs,
                services: vec![(unit, false); count],
                unprovided: None,
                payment,
                posted_bytes: expected,
            }
        };
        let case = CaseId(d);
        let mut closure = Closure {
            open: pin,
            head: AssignmentJournalHeadRow { assignment: id, next_ordinal: 2, last_frame: d, origin, retention_until_daa: 11 },
            case: Some(Case {
                used: AssignmentUseRow { assignment: id, case, result: ResultId(d), origin, binding: pin },
                head: JournalHeadRow { case, sequence: 2, previous: d, head: d, history: pin },
                services: CaseServicesV2 {
                    earned: 3,
                    paid: 0,
                    unpaid: 3,
                    source_units: 3,
                    unfilled_units: 0,
                    attempts: 1,
                    checked_relations: 0,
                    record_bytes: 0,
                    unresolved_admission: false,
                    unresolved_record_bytes: 0,
                    unresolved_relations: 0,
                    released_capital: 1,
                    liability: pin,
                    finish: pin,
                },
                worker: Some(AssignmentAuthorizedDueV2 {
                    source_leg: 0,
                    kind: AssignmentSettlementLegV2::WorkerPayment,
                    party,
                    recipient: d,
                    amount: 1,
                    receipt: pin,
                }),
            }),
            close: pin,
            window: Window { check_at: 20, refund_at: 21, refund_before: 22 },
            outcome: Outcome::Success(d),
            slots: vec![
                slot(Purpose::PosterA, 2, plan.poster_bytes),
                slot(Purpose::CaseC, 3, plan.case_bytes),
                slot(Purpose::ProverJoin, 2, plan.join_bytes),
                slot(Purpose::ProverJoin, 2, plan.join_bytes),
                slot(Purpose::ProverJoin, 2, plan.join_bytes),
            ],
        };
        assert_eq!(closure.projection_heap().unwrap(), plan.maximum_projection().unwrap());
        assert_eq!(borsh::object_length(&closure).unwrap() as u64, plan.closure_bytes);
        closure.check_terminal_plan(&plan).unwrap();
        // One negative finding replaces the unpaid retention unit. It is
        // neither a third fixed item nor an input to the Case account.
        for i in [0, 1, 2] {
            closure.slots[i].unprovided = Some(metadata::RetentionFailure { manifest: d, finding: pin, position: 3 });
            assert!(closure.check_terminal_plan(&plan).is_none());
            let omitted = closure.slots[i].services.pop().unwrap();
            assert_eq!(closure.check_terminal_plan(&plan).is_some(), i != 1);
            closure.slots[i].unprovided = None;
            closure.slots[i].services.push(omitted);
        }
        closure.check_terminal_plan(&plan).unwrap();
        closure.slots[0].posted_bytes -= 1;
        closure.slots[2].posted_bytes += 1;
        assert!(closure.check_terminal_plan(&plan).is_none());
    }

    #[test]
    fn full_inventory_prices_each_actual_balance_and_preserves_earlier_service_debits() {
        let (row, f, ..) = journal_fixture();
        let id = row.id();
        let pin = row.reservation;
        let plan = super::super::reservation::estimate(id, pin, 3, 3).unwrap();
        let leg = |n| BalanceLeg { initial: n, remaining: n, paid: 0, burned: 0, refunded: 0 };
        let mut close = pin;
        close.origin.accepted_tx_ordinal += 1;
        let mut total = plan.closure_bytes;
        for index in 0..5 {
            let original = NativeOutpoint { index, ..f.original_outpoint };
            let (purpose, limit, count, legs, refund) = match index {
                0 => (Purpose::PosterA, plan.poster_bytes, 2, [40, 15, 30, 15], 48),
                1 => (Purpose::CaseC, plan.case_bytes, 3, [0, 5, 10, 5], 17),
                _ => (Purpose::ProverJoin, plan.join_bytes, 2, [0, 5, 10, 5], 18),
            };
            let units: Vec<_> = (0..count)
                .map(|n| Unit {
                    account: original,
                    purpose: n,
                    id: Digest([10 * index as u8 + n + 1; 64]),
                    party: f.authorization.payer,
                    recipient: Digest([1; 64]),
                    amount: if index == 0 { 6 } else { 1 },
                    proof: pin,
                    position: 1,
                })
                .collect();
            let mut account = Account {
                assignment: id,
                purpose,
                original,
                current: original,
                contract: pin.digest,
                reservation: pin,
                liability: f.liability,
                owner: f.authorization.payer,
                refund: f.authorization.refund_payload,
                initial: legs.iter().sum(),
                legs: legs.map(leg),
                service: &units,
                burn: [0; 4],
                outcome: Outcome::Success(Digest([2; 64])),
                close,
            };
            let mut services: Vec<_> = units.iter().map(|u| (*u, false)).collect();
            let mut issued = Issued::new();
            let full = account.distributions(&issued).unwrap();
            assert_eq!(full.returned, refund);
            let extent = posted_extent(&account, &full, &services).unwrap();
            assert_eq!(extent, limit);
            total += extent;

            // A partially spent account requires the matching service
            // marker. Its smaller payment never creates room on another J.
            let first = units[0];
            account.current.index += 10;
            account.legs[1].paid = first.amount;
            account.legs[1].remaining -= first.amount;
            assert!(account.distributions(&issued).is_none());
            let other = (first.purpose, [99; 64]);
            issued.insert(other);
            assert!(account.distributions(&issued).is_none());
            issued.remove(&other);
            issued.insert((first.purpose, first.id.0));
            services[0].1 = true;
            let remaining = account.distributions(&issued).unwrap();
            assert_eq!(remaining.returned, refund);
            assert!(posted_extent(&account, &remaining, &services).unwrap() < limit);
        }
        assert_eq!(total, plan.total_bytes);
    }

    #[test]
    fn redo_finds_only_the_unique_native_prefix_across_equal_daa_payments() {
        let (row, ..) = journal_fixture();
        let root = Hash64::from_u64_word;
        let boundary = |ordinal, at, end| AssignmentControlBoundaryV2 {
            version: 2,
            revision: 1,
            assignment: row.id(),
            origin: AcceptedOrigin { accepted_tx_ordinal: ordinal, ..row.origin },
            selected_parent: NativeHash64([9; 64]),
            pre_event_root: Digest(root(at).as_bytes()),
            before_delta_end: end,
            populated_inputs: Digest([3; 64]),
            input_count: 1,
            fee: 1,
        };
        let records = [boundary(1, 10, 3), boundary(2, 11, 7), boundary(3, 12, 12)];
        for (index, &(at, first)) in [(10, 3), (11, 7), (12, 12)].iter().enumerate() {
            assert_eq!(next_debit(records.iter(), root(at), first), Some(index));
            assert_eq!(next_debit(records.iter(), root(at), first + 1), None);
            assert_eq!(next_debit(records.iter(), root(13), first), None);
        }
        assert_eq!(next_debit([&records[1], &records[1]].into_iter(), root(11), 7), None);
    }

    #[test]
    fn cold_reopen_orders_equal_daa_accounts_and_refuses_missing_full_carriers() {
        let (a, f, ..) = journal_fixture();
        let at = |block: u8, index: u32| AcceptedOrigin {
            accepting_block: NativeHash64([block; 64]),
            accepted_blue_score: u64::from(block),
            accepted_tx_ordinal: index,
            carrier_transaction: NativeHash64([block + index as u8; 64]),
            event_ordinal: 0,
            ..a.origin
        };
        let coin = |index| NativeOutpoint { index, ..f.original_outpoint };
        let mut records = [(coin(0), at(20, 3)), (coin(1), at(21, 0)), (coin(2), at(20, 1))];
        selected_order(&mut records).unwrap();
        assert_eq!(records.map(|(p, _)| p.index), [2, 0, 1]);
        let mut duplicate = records;
        duplicate[2].1 = duplicate[1].1;
        assert!(selected_order(&mut duplicate).is_none());
        let mut fork = records;
        fork[1].1.accepting_block = NativeHash64([31; 64]);
        assert!(selected_order(&mut fork).is_none());
        let mut seen = Vec::new();
        let mut restored = Vec::new();
        let mut fetch = |origin| {
            seen.push(origin);
            None
        };
        assert!(Source::Read { records: &mut restored, fetch: &mut fetch }.open(&records).is_none());
        assert_eq!(seen, vec![records[0].1]);
        assert!(restored.is_empty());
        assert!(Source::Cached(&[]).open(&records).is_none());
        assert_eq!(Source::Cached(&[]).open(&[]).unwrap().len(), 0);
    }
}
