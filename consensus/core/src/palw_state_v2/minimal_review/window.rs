//! Native MinimalGC2 review only. Both certificates run from the same
//! freeze, but the second role cannot start until the first has approved.
//! This does not add a second role to ordinary single-seat G14 contracts.

#[derive(Clone, Copy)]
pub(super) struct ReviewWindow {
    pub certificate_ms: u64,
    pub response_ms: u64,
    pub replacements: u16,
    pub startup_ms: u64,
}

impl ReviewWindow {
    pub(super) fn fits(self, resident: bool, freeze_ms: u64, deadline_ms: u64, daa: u64, deadline_daa: u64) -> bool {
        // The original facts DAA cut is inclusive. The separate Job-open
        // check is exclusive. Never project one clock onto the other.
        if daa > deadline_daa {
            return false;
        }
        let Some(cut) = freeze_ms.checked_add(self.certificate_ms) else { return false };
        if !resident {
            // Previously signed leases committed to the certificate cut only.
            return cut < deadline_ms;
        }
        self.response_ms
            .checked_mul(u64::from(self.replacements) + 1)
            .and_then(|role| role.checked_mul(2))
            .and_then(|both| cut.checked_add(both))
            .and_then(|approved| approved.checked_add(self.startup_ms))
            .is_some_and(|end| end < deadline_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: ReviewWindow = ReviewWindow { certificate_ms: 10, response_ms: 5, replacements: 2, startup_ms: 7 };

    #[test]
    fn concurrent_certificates_then_sequential_roles_and_supply() {
        // 100 + 10 + 2 * (1 + 2) * 5 + 7 = 147.
        assert!(W.fits(true, 100, 148, 9, 9));
        assert!(!W.fits(true, 100, 147, 9, 9));
        assert!(!W.fits(true, 100, 148, 10, 9));
        assert!(!W.fits(true, 101, 148, 9, 9));
    }

    #[test]
    fn no_replacements_still_needs_both_regular_responses() {
        let w = ReviewWindow { replacements: 0, ..W };
        assert!(!w.fits(true, 100, 127, 1, 2));
        assert!(w.fits(true, 100, 128, 1, 2));
    }

    #[test]
    fn prior_contract_keeps_its_certificate_cut() {
        assert!(W.fits(false, 100, 111, 9, 9));
        assert!(!W.fits(false, 100, 110, 9, 9));
        assert!(!W.fits(false, 100, 111, 10, 9));
    }

    #[test]
    fn no_wrapping_in_any_phase() {
        for w in [
            ReviewWindow { certificate_ms: u64::MAX, ..W },
            ReviewWindow { response_ms: u64::MAX, ..W },
            ReviewWindow { response_ms: u64::MAX / 2, replacements: 1, ..W },
            ReviewWindow { response_ms: u64::MAX / 2, replacements: 0, ..W },
            ReviewWindow { startup_ms: u64::MAX, ..W },
        ] {
            assert!(!w.fits(true, 100, u64::MAX - 1, 1, 2));
        }
        assert!(!W.fits(false, u64::MAX - 8, u64::MAX - 1, 1, 2));
    }
}
