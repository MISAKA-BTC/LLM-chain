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

/// The original native checkpoint and the monetary slot are captured
/// together. The boundary is local DATA, never decoded as an r1 event.
pub(in super::super) struct Posted {
    pub(super) slot: batch::Full,
    pub(super) boundary: AssignmentControlBoundaryV2,
    pub(super) interval: std::ops::Range<usize>,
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
    pub(super) fn capacity(&self) -> usize {
        self.slots.len()
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
    use misaka_palw_positive_contract::rows::NativeHash64;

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
