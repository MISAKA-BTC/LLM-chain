//! The first selected block at or beyond the original check threshold
//! must have a selected parent strictly below it. Two observations at
//! opposite ends of the window are insufficient to establish adjacency.
use super::*;
use misaka_palw_positive_contract::{assignment::rows::AssignmentJournalHeadRow, rows::NativeHash64};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Point {
    block: NativeHash64,
    daa: u64,
    blue: u64,
}

impl From<AcceptedOrigin> for Point {
    fn from(at: AcceptedOrigin) -> Self {
        Self { block: at.accepting_block, daa: at.accepted_daa, blue: at.accepted_blue_score }
    }
}

impl From<&PalwBlockContextV2> for Point {
    fn from(at: &PalwBlockContextV2) -> Self {
        Self { block: NativeHash64(at.block.as_bytes()), daa: at.daa_score, blue: at.blue_score }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Crossing {
    before: Point,
    first: Point,
}

impl Crossing {
    fn at(before: Point, first: Point, check_at: u64) -> Option<Self> {
        (before.block != first.block && before.blue < first.blue && before.daa < check_at && first.daa >= check_at)
            .then_some(Self { before, first })
    }

    fn from_carrier(carrier: &NativeAcceptedCaseCarriageV2, check_at: u64) -> Option<Option<Self>> {
        let before = carrier.prefix_state().ok()?.last_point()?;
        let current = carrier.origin();
        if carrier.selected_parent() != before.block
            || before.daa_score > current.accepted_daa
            || before.blue_score >= current.accepted_blue_score
            || before.block.as_bytes() == current.accepting_block.0
        {
            return None;
        }
        Some(Self::at(before.into(), current.into(), check_at))
    }
}

pub(super) struct Selection {
    crossing: Crossing,
    close: AcceptedMaterial,
    cursor: u64,
}

impl Selection {
    // The selected Assignment projection and (if present) the Case replay
    // have already checked the journal order. No reconstructed DAA or
    // substitute anchor when neither archive carries the actual crossing.
    pub(super) fn read(history: &History<'_>, head: AssignmentJournalHeadRow, window: Window) -> Option<Self> {
        let (_, controls) = history.journal.admissions();
        let case = history.journal.case().map(|a| a.records()).unwrap_or_default();
        let at = window.check_at;
        let close = history.phase.close;
        let parent = history.prefix.last_point()?;
        if head.assignment != history.open.assignment
            || head.next_ordinal != u64::try_from(controls.len()).ok()?.checked_add(1)?
            || !precedes(head.origin, close.origin)
            || close.origin.accepted_daa < window.refund_at
            || Point::from(history.phase.context) != Point::from(close.origin)
            || parent.block == history.phase.context.block
            || parent.daa_score > close.origin.accepted_daa
            || parent.blue_score >= close.origin.accepted_blue_score
        {
            return None;
        }
        let mut crossing = Crossing::at(parent.into(), close.origin.into(), at);
        for carrier in [
            controls.get(controls.partition_point(|r| r.carriage().origin().accepted_daa < at)).map(|r| r.carriage()),
            case.get(case.partition_point(|r| r.carriage().origin().accepted_daa < at)).map(|r| r.carriage()),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(actual) = Crossing::from_carrier(carrier, at)?
                && crossing.replace(actual).is_some_and(|old| old != actual)
            {
                return None;
            }
        }
        Some(Self { crossing: crossing?, close, cursor: head.next_ordinal })
    }

    // Positive evidence is a verified receipt and its physical ordinal.
    // No negative-receipt operation exists. Use the actual closure and
    // the end of its prefix only for a separately authenticated finding.
    fn outcome(
        &self,
        anchor: Option<(Point, Point)>,
        receipt: Option<(AcceptedMaterial, u64)>,
        original: ServiceEnd,
    ) -> Option<(ServiceEnd, u64)> {
        match (anchor, receipt, original) {
            (Some((before, first)), Some((proof, position)), ServiceEnd::Supplied(expected))
                if before == self.crossing.before && first == self.crossing.first && position < self.cursor && proof == expected =>
            {
                Some((ServiceEnd::Supplied(proof), position))
            }
            (None, None, ServiceEnd::NotProvided(proof)) if proof == self.close => {
                Some((ServiceEnd::NotProvided(self.close), self.cursor))
            }
            _ => None,
        }
    }

    pub(super) fn check(&self, entry: &Original<'_>, receipt: Option<(AcceptedMaterial, u64)>) -> Option<()> {
        let anchor = entry.confirmation.as_ref().map(|c| (c.before.into(), c.first.into()));
        let measured = &entry.measured;
        let verified = self.outcome(anchor, receipt, measured.final_check)?;
        (verified == (measured.final_check, measured.check_position)).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::identity::PUBKEY_BYTES;

    #[test]
    fn first_selected_retention_crossing_allows_a_jump_but_not_a_later_equal_daa_block() {
        let parent = Point { block: NativeHash64([1; 64]), daa: 18, blue: 5 };
        let first = Point { block: NativeHash64([2; 64]), daa: 21, blue: 7 };
        let later = Point { block: NativeHash64([3; 64]), daa: 21, blue: 8 };
        assert_eq!(Crossing::at(parent, first, 20), Some(Crossing { before: parent, first }));
        assert!(Crossing::at(parent, first, 21).is_some());
        assert!(Crossing::at(first, later, 21).is_none());
        assert!(Crossing::at(parent, first, 22).is_none());
        assert!(Crossing::at(parent, Point { block: parent.block, ..first }, 20).is_none());
        assert!(Crossing::at(parent, Point { blue: parent.blue, ..first }, 20).is_none());
    }

    #[test]
    fn retention_replay_requires_the_actual_branch_receipt_or_the_exact_native_closing_finding() {
        let (f, ..) = fixture(&[17; PUBKEY_BYTES]);
        let parent = Point::from(f.funding_origin);
        let first = Point { block: NativeHash64([2; 64]), daa: 20, blue: 11 };
        let mut proof = f.reservation;
        proof.origin.accepting_block = first.block;
        proof.origin.accepted_blue_score = first.blue;
        proof.origin.accepted_daa = first.daa;
        let mut close = proof;
        close.origin.accepting_block = NativeHash64([3; 64]);
        close.origin.accepted_blue_score += 1;
        close.origin.accepted_daa = 25;
        close.digest.0[0] ^= 1;
        let selected = Selection { crossing: Crossing::at(parent, first, 20).unwrap(), close, cursor: 4 };
        let anchor = Some((parent, first));
        let receipt = Some((proof, 3));
        let supplied = ServiceEnd::Supplied(proof);
        assert!(selected.outcome(anchor, receipt, supplied) == Some((supplied, 3)));
        for stale in [Point { block: NativeHash64([4; 64]), ..first }, Point { daa: 21, ..first }, Point { blue: 12, ..first }] {
            assert!(selected.outcome(Some((parent, stale)), receipt, supplied).is_none());
        }
        assert!(selected.outcome(Some((Point { daa: 11, ..parent }, first)), receipt, supplied).is_none());
        assert!(selected.outcome(anchor, Some((proof, 4)), supplied).is_none());
        assert!(selected.outcome(anchor, Some((close, 3)), supplied).is_none());
        assert!(selected.outcome(anchor, None, supplied).is_none());
        let failed = ServiceEnd::NotProvided(close);
        assert!(selected.outcome(None, None, failed) == Some((failed, 4)));
        assert!(selected.outcome(anchor, None, failed).is_none());
        assert!(selected.outcome(None, receipt, failed).is_none());
        let stale = AcceptedMaterial { digest: proof.digest, ..close };
        for missing in [ServiceEnd::Pending, ServiceEnd::Unavailable, supplied, ServiceEnd::NotProvided(stale)] {
            assert!(selected.outcome(None, None, missing).is_none());
        }
    }
}
