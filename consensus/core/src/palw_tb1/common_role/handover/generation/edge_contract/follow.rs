//! Timing only for an initial submission on the new paid path to Final.
//!
//! The caller authenticates the assignment, branch, receipt bodies and roots,
//! transaction identities and the original signed clocks. It must supply all
//! receipts from the same selected view, rule out pending or already attempted
//! submissions, and check the live owner's reservation, template and costs.
//! An edge number never authorizes signing or spending. Failure here does not
//! cancel existing duties, retries of retained packets or evidence retention.
use super::book::Slot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Original,
    G14,
    Final,
}

/// Absolute selected-parent ordinal and the DAA of that very header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub edge: u64,
    pub daa: u64,
}

/// The carrier and the direct selected child committing its acceptance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub included: Point,
    pub observed: Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub exec_certificate: Receipt,
    pub original: Option<Receipt>,
    pub panel_certificate: Option<Receipt>,
    pub g14: Option<Receipt>,
    pub final_receipt: Option<Receipt>,
}

/// All DAA bounds are absolute. Use the tightest applicable limits from
/// the actual registration, Court, draw and packets, never a quote forecast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Exact certificate windows [start, end), including any service cuts.
    pub exec: (u64, u64),
    pub panel: (u64, u64),
    /// Exclusive Original intake end, including signed funding constraints.
    pub original_end: u64,
    /// Exclusive draw/approval deadline.
    pub draw_end: u64,
    /// None before Original, then checked hard_until + 1 from its receipt.
    pub hard_end: Option<u64>,
    /// Inclusive last Final for the actual signed open.
    pub last_final: u64,
    /// Exclusive Final packet / funding expiry.
    pub final_end: u64,
}

impl Limits {
    /// Compare supplied packet constraints to the actual registered terms.
    /// An earlier packet expiry may narrow a window. A budget projection
    /// must never replace the signed inclusive last Final.
    pub(super) fn registered(&self, last: u64, end: u64, funded: u64) -> Result<Self, Error> {
        if last >= end || end > funded || self.last_final != last {
            return Err(Error::InvalidLimits);
        }
        Ok(Self {
            original_end: self.original_end.min(end),
            draw_end: self.draw_end.min(end),
            final_end: self.final_end.min(plus(funded, 1)?),
            ..*self
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Overflow,
    InvalidSlots,
    InvalidLimits,
    InvalidClock,
    MissingReceipt,
    AlreadyIncluded,
    WrongHistory,
    BeforeSlot,
    PastSlot,
    Occupied,
    CertificateWindow,
    OriginalWindow,
    ApprovalWindow,
    FinalWindow,
}

fn plus(edge: u64, n: u64) -> Result<u64, Error> {
    edge.checked_add(n).ok_or(Error::Overflow)
}

fn slot_at(slot: Slot, edge: u64) -> Result<(), Error> {
    if edge < slot.start {
        Err(Error::BeforeSlot)
    } else if edge >= slot.end {
        Err(Error::PastSlot)
    } else {
        Ok(())
    }
}

impl Receipt {
    fn at_parent(self, parent: Point) -> Result<(), Error> {
        if self.included.edge == 0
            || plus(self.included.edge, 1)? != self.observed.edge
            || self.observed.edge > parent.edge
            || self.included.daa > self.observed.daa
            || self.observed.daa > parent.daa
            || (self.observed.edge == parent.edge && self.observed != parent)
        {
            return Err(Error::WrongHistory);
        }
        Ok(())
    }

    fn before(self, next: Point) -> Result<(), Error> {
        if self.observed.edge >= next.edge || self.observed.daa > next.daa {
            return Err(Error::WrongHistory);
        }
        Ok(())
    }
}

fn certificate(receipt: Receipt, parent: Point, (start, end): (u64, u64)) -> Result<(), Error> {
    receipt.at_parent(parent)?;
    // The certificate itself, not its observing child, must fit the window.
    if !(start..end).contains(&receipt.included.daa) {
        return Err(Error::CertificateWindow);
    }
    Ok(())
}

/// Check exactly the next selected edge, not a later free edge. The slots
/// are the booked [Original, G14, Final] in the shared absolute coordinate.
/// No Blue delta or positive DAA increment is assumed. Call only after the
/// EXEC/PANEL booking and the relevant native publication gates are verified.
pub fn check(
    slots: &[Slot; 3],
    stage: Stage,
    parent: Point,
    candidate_daa: u64,
    occupied: bool,
    seen: &Seen,
    limits: &Limits,
) -> Result<u64, Error> {
    let [original, approval, final_slot] = *slots;
    // RFC-0014: original.end + 1 <= first PANEL freeze, with eight more
    // edges to approval. The last approval also needs an observing child.
    if slots.iter().any(|s| s.start == 0 || s.start >= s.end || s.load[0] != 1)
        || plus(original.end, 9)? > approval.start
        || plus(approval.end, 1)? > final_slot.start
    {
        return Err(Error::InvalidSlots);
    }
    if limits.exec.0 >= limits.exec.1
        || limits.exec.1 > limits.panel.0
        || limits.panel.0 >= limits.panel.1
        || (stage == Stage::Original) != limits.hard_end.is_none()
    {
        return Err(Error::InvalidLimits);
    }
    let next = Point { edge: plus(parent.edge, 1)?, daa: candidate_daa };
    if next.daa < parent.daa {
        return Err(Error::InvalidClock);
    }
    if seen.final_receipt.is_some()
        || (stage != Stage::Final && seen.g14.is_some())
        || (stage == Stage::Original && seen.original.is_some())
    {
        return Err(Error::AlreadyIncluded);
    }
    if occupied {
        return Err(Error::Occupied);
    }
    certificate(seen.exec_certificate, parent, limits.exec)?;
    let original_at = match stage {
        Stage::Original => {
            if seen.panel_certificate.is_some() {
                return Err(Error::WrongHistory);
            }
            next
        }
        Stage::G14 | Stage::Final => {
            let receipt = seen.original.ok_or(Error::MissingReceipt)?;
            receipt.at_parent(parent)?;
            receipt.included
        }
    };
    seen.exec_certificate.before(original_at)?;
    slot_at(original, original_at.edge)?;
    if original_at.daa >= limits.original_end || original_at.daa >= limits.panel.0 {
        return Err(Error::OriginalWindow);
    }
    // The optimistic bound for still unobserved stages is the same DAA,
    // subject to the PANEL certificate floor. It never replaces a receipt.
    let earliest_final = next.daa.max(limits.panel.0);
    if earliest_final > limits.last_final || earliest_final >= limits.final_end {
        return Err(Error::FinalWindow);
    }
    if limits.panel.0 >= limits.draw_end {
        return Err(Error::ApprovalWindow);
    }
    if stage == Stage::Original {
        return Ok(next.edge);
    }

    let source = seen.original.ok_or(Error::MissingReceipt)?;
    let panel = seen.panel_certificate.ok_or(Error::MissingReceipt)?;
    certificate(panel, parent, limits.panel)?;
    source.before(panel.included)?;
    // Earliest PANEL freeze is at least original.end + 1, followed by
    // three stability edges, short freeze, release and certificate.
    if panel.included.edge < plus(original.end, 7)? || source.observed.daa >= limits.panel.0 {
        return Err(Error::WrongHistory);
    }
    let approval_at = if stage == Stage::Final {
        let receipt = seen.g14.ok_or(Error::MissingReceipt)?;
        receipt.at_parent(parent)?;
        receipt.before(next)?;
        slot_at(final_slot, next.edge)?;
        receipt.included
    } else {
        next
    };
    panel.before(approval_at)?;
    slot_at(approval, approval_at.edge)?;
    // Apply the draw and hard ends to the actual approval, never to a
    // later Final. The Final still needs its own unexpired original terms.
    let hard_end = limits.hard_end.ok_or(Error::InvalidLimits)?;
    if approval_at.daa >= limits.draw_end.min(hard_end) {
        return Err(Error::ApprovalWindow);
    }
    Ok(next.edge)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOTS: [Slot; 3] = [
        Slot { start: 110, end: 112, load: [1; 9] },
        Slot { start: 121, end: 123, load: [1; 9] },
        Slot { start: 124, end: 127, load: [1; 9] },
    ];

    fn point(edge: u64, daa: u64) -> Point {
        Point { edge, daa }
    }

    fn receipt(edge: u64, daa: u64) -> Receipt {
        Receipt { included: point(edge, daa), observed: point(edge + 1, daa) }
    }

    fn inputs(stage: Stage) -> (Seen, Limits) {
        let later = stage != Stage::Original;
        let seen = Seen {
            exec_certificate: receipt(108, 107),
            original: later.then_some(receipt(111, 108)),
            panel_certificate: later.then_some(receipt(119, 109)),
            g14: (stage == Stage::Final).then_some(receipt(122, 109)),
            final_receipt: None,
        };
        let limits = Limits {
            exec: (101, 108),
            panel: (109, 117),
            original_end: 109,
            draw_end: 111,
            hard_end: later.then_some(110),
            last_final: 114,
            final_end: 120,
        };
        (seen, limits)
    }

    #[test]
    fn budget_ceiling_does_not_extend_a_registered_final() {
        let l = Limits {
            exec: (1541, 1548),
            panel: (1549, 1557),
            original_end: 14000,
            draw_end: 14001,
            hard_end: None,
            last_final: 1556,
            final_end: 17000,
        };
        assert_eq!(l.registered(1553, 13796, 16797), Err(Error::InvalidLimits));
        let signed = Limits { last_final: 1553, ..l };
        let checked = signed.registered(1553, 13796, 16797).unwrap();
        assert_eq!((checked.original_end, checked.draw_end, checked.final_end), (13796, 13796, 16798));
        assert_eq!(signed.registered(1553, 1553, 16797), Err(Error::InvalidLimits));
        assert_eq!(signed.registered(1553, 13796, 13795), Err(Error::InvalidLimits));
        assert_eq!(signed.registered(1553, 13796, u64::MAX), Err(Error::Overflow));
        let early = Limits { final_end: 1551, ..signed };
        assert_eq!(early.registered(1553, 13796, 16797).unwrap().final_end, 1551);
    }

    #[test]
    fn only_the_actual_next_edge_can_use_a_half_open_slot() {
        for (stage, daa, start, end) in [(Stage::Original, 107, 110, 112), (Stage::G14, 109, 121, 123), (Stage::Final, 109, 124, 127)]
        {
            let (seen, limits) = inputs(stage);
            for edge in [start, end - 1] {
                assert_eq!(check(&SLOTS, stage, point(edge - 1, daa), daa, false, &seen, &limits), Ok(edge));
            }
            assert_eq!(check(&SLOTS, stage, point(end - 1, daa), daa, false, &seen, &limits), Err(Error::PastSlot));
            assert_eq!(check(&SLOTS, stage, point(start - 1, daa), daa, true, &seen, &limits), Err(Error::Occupied));
        }
    }

    #[test]
    fn no_fast_forward_to_reserved_edges_even_if_receipts_are_ready() {
        let (mut seen, limits) = inputs(Stage::Original);
        seen.exec_certificate = receipt(104, 107);
        assert_eq!(check(&SLOTS, Stage::Original, point(108, 107), 107, false, &seen, &limits), Err(Error::BeforeSlot));
        let (mut seen, limits) = inputs(Stage::Final);
        seen.g14 = Some(receipt(121, 109));
        assert_eq!(check(&SLOTS, Stage::Final, point(122, 109), 109, false, &seen, &limits), Err(Error::BeforeSlot));
        let mut slots = SLOTS;
        slots[1].start += 1;
        let (seen, limits) = inputs(Stage::G14);
        assert_eq!(check(&slots, Stage::G14, point(120, 109), 109, false, &seen, &limits), Err(Error::BeforeSlot));
    }

    #[test]
    fn direct_observation_must_already_be_in_the_parent() {
        let (seen, limits) = inputs(Stage::G14);
        for panel in [
            receipt(120, 109), // child is the candidate
            receipt(118, 109), // no room for PANEL stability after Original
            Receipt { included: point(119, 109), observed: point(119, 109) },
            Receipt { included: point(119, 109), observed: point(121, 109) },
        ] {
            let bad = Seen { panel_certificate: Some(panel), ..seen };
            assert_eq!(check(&SLOTS, Stage::G14, point(120, 109), 109, false, &bad, &limits), Err(Error::WrongHistory));
        }
        assert_eq!(check(&SLOTS, Stage::G14, point(120, 110), 110, false, &seen, &limits), Err(Error::WrongHistory));
        let (mut seen, limits) = inputs(Stage::Final);
        seen.g14 = Some(receipt(123, 109));
        assert_eq!(check(&SLOTS, Stage::Final, point(123, 109), 109, false, &seen, &limits), Err(Error::WrongHistory));
    }

    #[test]
    fn reject_missing_or_repeated_carriers_and_out_of_order_receipts() {
        let (seen, limits) = inputs(Stage::Final);
        for missing in [Seen { original: None, ..seen }, Seen { panel_certificate: None, ..seen }, Seen { g14: None, ..seen }] {
            assert_eq!(check(&SLOTS, Stage::Final, point(123, 109), 109, false, &missing, &limits), Err(Error::MissingReceipt));
        }
        let complete = Seen { final_receipt: Some(receipt(124, 109)), ..seen };
        for stage in [Stage::Original, Stage::G14, Stage::Final] {
            let (_, limits) = inputs(stage);
            assert_eq!(check(&SLOTS, stage, point(125, 109), 109, false, &complete, &limits), Err(Error::AlreadyIncluded));
        }
        let (mut early, limits) = inputs(Stage::Original);
        early.panel_certificate = seen.panel_certificate;
        assert_eq!(check(&SLOTS, Stage::Original, point(109, 107), 107, false, &early, &limits), Err(Error::WrongHistory));
    }

    #[test]
    fn past_actual_carriers_must_fit_their_own_slots_and_clocks() {
        let (seen, limits) = inputs(Stage::Final);
        let at = |history: Seen| check(&SLOTS, Stage::Final, point(125, 110), 111, false, &history, &limits);
        assert_eq!(at(Seen { original: Some(receipt(112, 108)), ..seen }), Err(Error::PastSlot));
        assert_eq!(at(Seen { g14: Some(receipt(123, 109)), ..seen }), Err(Error::PastSlot));
        assert_eq!(at(Seen { exec_certificate: receipt(108, 108), ..seen }), Err(Error::CertificateWindow));
        assert_eq!(at(Seen { panel_certificate: Some(receipt(119, 108)), ..seen }), Err(Error::CertificateWindow));
        assert_eq!(at(Seen { original: Some(receipt(111, 109)), ..seen }), Err(Error::OriginalWindow));
        assert_eq!(at(Seen { g14: Some(receipt(122, 110)), ..seen }), Err(Error::ApprovalWindow));
    }

    #[test]
    fn earlier_clock_cannot_be_rebased_on_late_observation() {
        let (mut seen, limits) = inputs(Stage::Original);
        seen.exec_certificate.observed.daa = 108;
        // The certificate itself was accepted before the exclusive end.
        let at = |daa, limits: Limits| check(&SLOTS, Stage::Original, point(109, 108), daa, false, &seen, &limits);
        assert_eq!(at(108, limits), Ok(110));
        assert_eq!(at(107, limits), Err(Error::InvalidClock));
        assert_eq!(at(108, Limits { original_end: 108, ..limits }), Err(Error::OriginalWindow));
        assert_eq!(at(108, Limits { last_final: 108, ..limits }), Err(Error::FinalWindow));
        assert_eq!(at(108, Limits { draw_end: 109, ..limits }), Err(Error::ApprovalWindow));
    }

    #[test]
    fn g14_uses_both_exclusive_ends_and_preserves_the_final_ceiling() {
        let (seen, limits) = inputs(Stage::G14);
        let at = |daa, limits: Limits| check(&SLOTS, Stage::G14, point(120, 109), daa, false, &seen, &limits);
        assert_eq!(at(109, Limits { last_final: 109, ..limits }), Ok(121));
        assert_eq!(at(110, limits), Err(Error::ApprovalWindow));
        assert_eq!(at(111, Limits { hard_end: Some(115), ..limits }), Err(Error::ApprovalWindow));
        assert_eq!(at(110, Limits { last_final: 109, ..limits }), Err(Error::FinalWindow));
        assert_eq!(at(109, Limits { hard_end: None, ..limits }), Err(Error::InvalidLimits));
    }

    #[test]
    fn final_inclusion_is_inclusive_without_reopening_g14() {
        let (seen, limits) = inputs(Stage::Final);
        let at = |daa, limits: Limits| check(&SLOTS, Stage::Final, point(123, 109), daa, false, &seen, &limits);
        assert_eq!(at(114, limits), Ok(124));
        assert_eq!(at(115, limits), Err(Error::FinalWindow));
        assert_eq!(at(114, Limits { final_end: 114, ..limits }), Err(Error::FinalWindow));
        assert_eq!(at(114, Limits { hard_end: Some(109), ..limits }), Err(Error::ApprovalWindow));
    }

    #[test]
    fn inconsistent_history_cannot_create_room_by_reversing_daa() {
        let (mut seen, limits) = inputs(Stage::Final);
        seen.panel_certificate = Some(receipt(119, 110));
        assert_eq!(check(&SLOTS, Stage::Final, point(124, 111), 111, false, &seen, &limits), Err(Error::WrongHistory));
        seen.panel_certificate = Some(Receipt { included: point(119, 110), observed: point(120, 109) });
        assert_eq!(check(&SLOTS, Stage::Final, point(124, 111), 111, false, &seen, &limits), Err(Error::WrongHistory));
    }

    #[test]
    fn malformed_reservations_and_overflow_are_rejected() {
        let (seen, limits) = inputs(Stage::Original);
        let at = |slots: &[Slot; 3]| check(slots, Stage::Original, point(109, 107), 107, false, &seen, &limits);
        let mut slots = SLOTS;
        slots[2].load[0] = 0;
        assert_eq!(at(&slots), Err(Error::InvalidSlots));
        slots = SLOTS;
        slots[1].end = slots[2].start;
        assert_eq!(at(&slots), Err(Error::InvalidSlots));
        slots[1].end = u64::MAX;
        assert_eq!(at(&slots), Err(Error::Overflow));
        assert_eq!(check(&SLOTS, Stage::Original, point(u64::MAX, 107), 107, false, &seen, &limits), Err(Error::Overflow));
    }
}
