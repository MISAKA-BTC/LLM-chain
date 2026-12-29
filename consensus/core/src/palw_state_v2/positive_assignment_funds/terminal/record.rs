//! The two separately reserved records have different lifetimes. Freeze
//! the complete inventory once, in original account order. The subsequent
//! spends have their own accepted order and therefore their own ordinals.
//! Neither these projections nor archived bytes authorize a new Open.
use super::*;
use crate::palw_state_v2::positive_assignment_case::CaseServicesV2;
use misaka_palw_positive_contract::{
    assignment::rows::{AssignmentJournalHeadRow, AssignmentUseRow},
    rows::JournalHeadRow,
};

#[derive(Debug, PartialEq, Eq)]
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
    payment: Payment,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Case {
    pub used: AssignmentUseRow,
    pub head: JournalHeadRow,
    pub services: CaseServicesV2,
    pub worker: Option<AssignmentAuthorizedDueV2>,
}

#[derive(Debug, PartialEq, Eq)]
pub(in super::super) struct Closure {
    pub(super) open: AcceptedMaterial,
    pub(super) head: AssignmentJournalHeadRow,
    pub(super) case: Option<Case>,
    pub(super) close: AcceptedMaterial,
    pub(super) window: Window,
    pub(super) outcome: Outcome,
    slots: Vec<Slot>,
}

/// Borrow the selected block's native delta for replay. No copied ledger,
/// new wire field or alternate journal is accepted for these writes.
pub(in super::super) struct Spend<'a> {
    pub carrier: &'a NativeAcceptedCaseCarriageV2,
    pub delta: &'a PalwStateDeltaV2,
    pub interval: std::ops::Range<usize>,
}

impl<'a> Spend<'a> {
    pub(super) fn entries(&self) -> Option<&'a [PalwDeltaEntryV2]> {
        interval(self.delta, self.carrier.origin(), self.interval.clone())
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

pub(in super::super) struct Retained<'a> {
    pub closure: &'a Closure,
    pub completed: &'a [batch::Full],
    pub spends: &'a [Spend<'a>],
}

fn inventory(accounts: &[Account<'_>], frozen: &batch::Frozen) -> Option<Vec<Slot>> {
    if accounts.is_empty() || accounts.len() != frozen.payments.len() || accounts.len() != frozen.issued.len() {
        return None;
    }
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
            services,
            payment: payment.clone(),
        });
    }
    Some(slots)
}

impl Closure {
    pub(super) fn capture(
        open: AcceptedMaterial,
        head: AssignmentJournalHeadRow,
        case: Option<Case>,
        window: Window,
        accounts: &[Account<'_>],
        frozen: &batch::Frozen,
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
        Some(Self { open, head, case, close, window, outcome, slots: inventory(accounts, frozen)? })
    }
}
