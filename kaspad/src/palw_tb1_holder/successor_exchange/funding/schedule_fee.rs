//! A fee-plan row identifies a lookup, never spending authority. Openings
//! require a live native preview. The remaining packets can only come from
//! the holder's selected SCHEDULE round, never an approved-directory file.
use super::{CandidateGuard, Hash64, invalid, io, schedule_reservation_intent};
use kaspa_consensus_core::{
    palw_state_v2::exec_carrier::control::{RESERVE, RESERVE_V2},
    palw_unified_carrier_and_eligibility_v1::schedule::SCHEDULE_FREEZE_TAG,
};

const PUBLICATIONS: [(&str, &[u8; 8]); 4] = [
    ("schedule-vss-", b"TB1VSP01"),
    ("schedule-ready-", b"TB1RDY01"),
    ("schedule-freeze-", SCHEDULE_FREEZE_TAG),
    ("schedule-batch-", b"TB1REL01"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Row {
    Opening(Hash64),
    Publication(&'static [u8; 8]),
}

impl Row {
    pub(super) fn lookup(name: &str) -> Option<Self> {
        if let Some(intent) = schedule_reservation_intent(name) {
            return Some(Self::Opening(intent));
        }
        PUBLICATIONS.iter().find_map(|&(prefix, tag)| name.starts_with(prefix).then_some(Self::Publication(tag)))
    }

    /// Do not reopen legacy ROLE funding or the original V1 reservation
    /// under a selected edge. A read failure is never a positive projection.
    pub(super) fn check(self, payload: &[u8], selected_edge: bool) -> io::Result<()> {
        let matches = match self {
            Self::Opening(_) => payload.starts_with(RESERVE_V2) || (!selected_edge && payload.starts_with(RESERVE)),
            Self::Publication(tag) => payload.starts_with(tag),
        };
        if !matches {
            return Err(invalid("SCHEDULE fee request differs from the selected packet kind"));
        }
        Ok(())
    }
}

/// A submission has no access to the original local row name. Shared legacy
/// tags only tighten the publication guard when a schedule holder is enabled.
pub(super) fn publication(payload: &[u8]) -> bool {
    PUBLICATIONS.iter().any(|&(_, tag)| payload.starts_with(tag))
}

/// An income probe consumes only its own visit. Permit one pass over
/// remaining *fixed* schedule inputs without advancing past the next income
/// probe. A missing or stale generation still aborts the entire pass.
#[derive(Default)]
pub(super) struct Scan {
    after_income: bool,
}

impl Scan {
    pub(super) fn probed_income(
        &mut self,
        generation: Option<u64>,
        native: &dyn kaspa_consensus_core::api::ConsensusApi,
    ) -> io::Result<()> {
        CandidateGuard(Some(generation.ok_or(io::ErrorKind::WouldBlock)?)).check(native)?;
        self.after_income = true;
        Ok(())
    }

    pub(super) fn visit(&self, next: &mut usize, following: usize, fixed: bool, kind: Option<Row>) -> bool {
        if self.after_income {
            return fixed && kind.is_some();
        }
        *next = following;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::api::ConsensusApi;

    struct View(u64);

    impl ConsensusApi for View {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.0)
        }
    }

    #[test]
    fn selected_edge_never_accepts_a_legacy_reservation_or_a_role_payment() {
        let id = Hash64::from_u64_word(55);
        let opening = Row::lookup(&format!("reservation-{id}.packet")).unwrap();
        assert_eq!(opening, Row::Opening(id));
        assert!(opening.check(RESERVE_V2, true).is_ok());
        assert!(opening.check(RESERVE, false).is_ok());
        assert!(opening.check(RESERVE, true).is_err());
        assert!(opening.check(b"TB1KEY06", true).is_err());
        assert!(Row::lookup("role-freeze.packet").is_none());
        assert!(Row::lookup("duty-key-0.packet").is_none());
        assert!(Row::lookup("schedule-conflict-0.packet").is_none());
        assert!(Row::lookup(&format!("reservation-{id}.packet.old")).is_none());
    }

    #[test]
    fn schedule_publication_guards_require_matching_family_before_payment() {
        let id = Hash64::from_u64_word(56);
        for (name, tag) in [
            (format!("schedule-freeze-{id}.packet"), SCHEDULE_FREEZE_TAG),
            (format!("schedule-batch-{id}.packet"), b"TB1REL01"),
            (format!("schedule-ready-{id}-1-2"), b"TB1RDY01"),
            (format!("schedule-vss-{id}-1-2-0-0.packet"), b"TB1VSP01"),
        ] {
            let row = Row::lookup(&name).unwrap();
            assert!(publication(tag));
            assert!(row.check(tag, true).is_ok());
            assert!(row.check(RESERVE_V2, true).is_err());
            assert!(row.check(b"TB1REL03", false).is_err());
        }
        assert!(!publication(b"TB1REL03"));
    }

    #[test]
    fn unavailable_income_leaves_fixed_window_open_and_next_income_visit_intact() {
        let mut scan = Scan::default();
        let mut next = 0;
        let publication = Row::lookup("schedule-ready-round-1-2");
        assert!(scan.visit(&mut next, 1, false, publication));
        scan.probed_income(Some(7), &View(7)).unwrap();
        assert!(!scan.visit(&mut next, 2, false, publication));
        assert!(!scan.visit(&mut next, 3, true, None));
        assert!(scan.visit(&mut next, 4, true, Some(Row::Opening(Hash64::from_u64_word(88)))));
        assert!(scan.visit(&mut next, 0, true, publication));
        assert_eq!(next, 1);
        assert!(Scan::default().visit(&mut next, 2, false, publication));
        assert_eq!(next, 2);
    }

    #[test]
    fn income_probe_fails_closed_when_the_same_tip_changes_generation() {
        for generation in [Some(8), None] {
            let mut scan = Scan::default();
            let error = scan.probed_income(generation, &View(9)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
            assert!(!scan.after_income);
        }
    }
}
