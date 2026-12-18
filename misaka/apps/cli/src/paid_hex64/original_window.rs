//! A forecast from a template never expires a miner authorization. A selected
//! header binds its parent's state, so the caller must also inspect its body.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntakeEnd {
    Panel(u64),
    PostFinal(u64),
}

impl IntakeEnd {
    /// Blue strictly increases. DAA may stay flat, including on the last
    /// admissible DAA. Return the first excluded score for the worker report.
    pub fn selected(tip_blue: u64, tip_daa: u64, panel_close: u64, last_final: Option<u64>) -> Option<Self> {
        if tip_blue.saturating_add(1) >= panel_close {
            return Some(Self::Panel(panel_close));
        }
        last_final.filter(|last| tip_daa > *last).and_then(|last| last.checked_add(1)).map(Self::PostFinal)
    }

    pub fn limits(self) -> (Option<u64>, Option<u64>) {
        match self {
            Self::Panel(blue) => (Some(blue), None),
            Self::PostFinal(daa) => (None, Some(daa)),
        }
    }
}

#[derive(Debug)]
pub struct FinalClockWait;

impl FinalClockWait {
    pub fn needed(tip_daa: u64, candidate_daa: u64, last_final: Option<u64>) -> bool {
        last_final.is_some_and(|last| tip_daa <= last && candidate_daa > last)
    }
}

impl std::fmt::Display for FinalClockWait {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("only the candidate has passed the signed Final deadline")
    }
}

impl std::error::Error for FinalClockWait {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_can_reopen_at_the_same_selected_final_daa() {
        let last = Some(116);
        assert_eq!(IntakeEnd::selected(98, 116, 100, last), None);
        assert!(FinalClockWait::needed(116, 117, last));
        assert!(!FinalClockWait::needed(116, 116, last));
        assert!(!FinalClockWait::needed(117, 118, last));
        assert_eq!(IntakeEnd::selected(98, 117, 100, last).unwrap().limits(), (None, Some(117)));
    }

    #[test]
    fn panel_exclusion_and_legacy_no_final_deadline_are_preserved() {
        for last in [None, Some(116)] {
            assert_eq!(IntakeEnd::selected(99, 115, 100, last).unwrap().limits(), (Some(100), None));
            assert_eq!(IntakeEnd::selected(u64::MAX, 115, u64::MAX, last), Some(IntakeEnd::Panel(u64::MAX)));
        }
        assert_eq!(IntakeEnd::selected(98, 117, 100, None), None);
        assert!(!FinalClockWait::needed(116, 117, None));
        assert_eq!(IntakeEnd::selected(98, u64::MAX, 100, Some(u64::MAX)), None);
    }
}
