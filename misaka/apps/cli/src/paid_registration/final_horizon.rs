//! Optimistic necessary conditions for a fresh ordinary v4 registration.
//! All inputs are native candidate/contract fields. No wall clock, target
//! rate, assumed DAA advance, or prediction of future selected receipts.
use std::ops::Range;

pub(crate) struct Candidate {
    pub blue: u64,
    pub daa: u64,
    pub max_daa_step: u64,
    pub exec_certificate: Range<u64>,
    pub panel_blue: u64,
    pub panel_release: u64,
    pub panel_certificate: Range<u64>,
    pub panel_end: u64,
    pub latest_funded_original: u64,
    pub hard: u64,
    pub draw_end: u64,
    pub last_final: u64,
    pub funded: u64,
}

pub(crate) fn check(c: Candidate) -> Result<(), &'static str> {
    if c.max_daa_step == 0
        || c.exec_certificate.is_empty()
        || c.panel_certificate.is_empty()
        || c.exec_certificate.start <= c.daa
        || c.panel_release <= c.daa
        || c.panel_certificate.start < c.panel_release
        || c.panel_certificate.end > c.panel_end
    {
        return Err("invalid publication interval or DAA bound");
    }
    // receipt::check_fresh_paid already places EXEC publication before
    // PANEL. Here bound the *latest* possible Original for its G14 clock.
    // The Original needs an observing child followed by the PANEL close.
    // Each selected edge consumes >= 1 Blue and may consume zero DAA.
    let edges =
        c.panel_blue.checked_sub(c.blue).and_then(|n| n.checked_sub(2)).ok_or("no space to observe Original before PANEL close")?;
    let reach = u128::from(c.daa) + u128::from(edges) * u128::from(c.max_daa_step);
    let latest_close = c.panel_release - 1;
    let latest = c.latest_funded_original.min(c.last_final).min(latest_close).min(u64::try_from(reach).unwrap_or(u64::MAX));
    if c.exec_certificate.start > latest {
        return Err("EXEC certificate cannot precede a funded Original and PANEL close");
    }

    // Private publication::position packs Blue in 30 bits and uses the
    // upper 32 for DAA, including daa_start(deadline_exclusive). From PANEL
    // close: three stability edges, ShortFreeze, Release, Certificate.
    // The signing parent must already have reached the certificate cut.
    let first = c.panel_certificate.start;
    let from_exec = (first - c.daa).div_ceil(c.max_daa_step);
    let from_close = (first - latest_close).div_ceil(c.max_daa_step);
    let certificate = (u128::from(c.panel_blue) + 6)
        .max(u128::from(c.blue) + u128::from(from_exec) + 1)
        .max(u128::from(c.panel_blue) + u128::from(from_close) + 1);
    if c.panel_end > u64::from(u32::MAX) || certificate > u128::from(u32::MAX / 4) {
        return Err("PANEL certificate exceeds the private publication position");
    }

    // The selected child exposes the certificate, then G14 is carried;
    // another child exposes G14, then Final is carried. These four edges
    // may all have the certificate DAA. No fixed subsequent Blue cut applies.
    // Draw end is exclusive, hard_until and last_final_daa are inclusive.
    let latest_hard = latest.checked_add(c.hard).ok_or("G14 clock overflow")?;
    if first >= c.draw_end || first > latest_hard {
        return Err("PANEL certificate leaves no G14 approval window");
    }
    if first > c.last_final || first > c.funded {
        return Err("PANEL certificate leaves no funded Final window");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate() -> Candidate {
        Candidate {
            blue: 3000,
            daa: 1533,
            max_daa_step: 2,
            exec_certificate: 1541..1548,
            panel_blue: 3016,
            panel_release: 1549,
            panel_certificate: 1549..1557,
            panel_end: 1557,
            latest_funded_original: 1600,
            hard: 80,
            draw_end: 1700,
            last_final: 1549,
            funded: 2000,
        }
    }

    #[test]
    fn same_daa_can_cover_certificate_approval_and_final() {
        assert!(check(candidate()).is_ok());
        assert!(check(Candidate { last_final: 1548, ..candidate() }).is_err());
        assert!(check(Candidate { funded: 1548, ..candidate() }).is_err());
        assert!(check(Candidate { draw_end: 1549, ..candidate() }).is_err());
    }

    #[test]
    fn certificate_cut_can_miss_final_even_when_release_fits() {
        let split = || Candidate { panel_certificate: 1561..1568, panel_end: 1568, ..candidate() };
        assert!(check(Candidate { last_final: 1560, ..split() }).is_err());
        assert!(check(Candidate { last_final: 1561, ..split() }).is_ok());
        assert!(check(Candidate { panel_certificate: 1561..1561, ..split() }).is_err());
    }

    #[test]
    fn original_clock_uses_certificate_and_funding_bounds() {
        let split = || Candidate { exec_certificate: 1545..1548, ..candidate() };
        assert!(check(Candidate { latest_funded_original: 1544, ..split() }).is_err());
        assert!(check(Candidate { latest_funded_original: 1545, ..split() }).is_ok());
    }

    #[test]
    fn optimistic_hard_deadline_uses_latest_possible_original() {
        // Synthetic narrow hard clock. At most 14 edges up to Original.
        // 1533 + 14 = 1547. A two-DAA hard window still includes 1549.
        let narrow = || Candidate { max_daa_step: 1, hard: 2, ..candidate() };
        assert!(check(narrow()).is_ok());
        assert!(check(Candidate { hard: 1, ..narrow() }).is_err());
        assert!(check(Candidate { hard: 1, max_daa_step: 2, ..narrow() }).is_ok());
        assert!(check(Candidate { hard: 1, latest_funded_original: 1547, ..candidate() }).is_err());
    }

    #[test]
    fn last_representable_certificate_does_not_cap_later_final_blue() {
        let limit = u64::from(u32::MAX / 4);
        let edge = || Candidate { blue: limit - 22, panel_blue: limit - 6, ..candidate() };
        assert!(check(edge()).is_ok());
        assert!(check(Candidate { panel_blue: limit - 5, ..edge() }).is_err());
        assert!(check(Candidate { panel_certificate: 1561..1568, panel_end: 1568, last_final: 1561, ..edge() }).is_err());
        assert!(check(Candidate { panel_end: u64::from(u32::MAX) + 1, ..candidate() }).is_err());
    }

    #[test]
    fn no_clock_wrap_or_synthetic_room() {
        assert!(check(Candidate { max_daa_step: 0, ..candidate() }).is_err());
        assert!(check(Candidate { max_daa_step: u64::MAX, ..candidate() }).is_ok());
        assert!(check(Candidate { panel_blue: 3001, ..candidate() }).is_err());
        assert!(check(Candidate { panel_blue: u64::MAX, ..candidate() }).is_err());
        assert!(check(Candidate { hard: u64::MAX, ..candidate() }).is_err());
    }
}
