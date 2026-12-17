//! Publication subwindows for a newly authorized isolated TB1 assignment.
//! The owner selects this rule from the signed assignment before calling it.
//! Existing assignments use their original windows, including after a fence.

use crate::palw_tb1::rebootstrap::{RecoveryPurpose, RecoveryRound};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;
use std::ops::Range;

/// Half-open cut points, relative to the signed release-from DAA, in EXEC,
/// PANEL, ROLE order. The profile commitment must bind these ordered offsets.
pub const CUT_OFFSETS: [u64; 7] = [3, 10, 3, 12, 3, 11, 21];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    ShortFreeze,
    Release,
    Certificate,
    Handover,
}

impl Service {
    /// Index in the original TB1 per-purpose price table. The provisional
    /// freeze certificate and ROLE authorization both spend phase seven.
    pub(crate) const fn stage(self) -> usize {
        match self {
            Self::Release => 6,
            Self::ShortFreeze | Self::Certificate | Self::Handover => 7,
        }
    }
}

/// The signed statement contains the absolute half-open boundaries of all
/// three purposes, in the same order as the RecoveryPlan. Both peers derive
/// these bytes independently before accepting a new authorized assignment.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize)]
pub struct SplitWindows([PurposeWindows; 3]);

impl SplitWindows {
    pub fn from_rounds(rounds: &[RecoveryRound; 3]) -> io::Result<Self> {
        Self::from_outer(std::array::from_fn(|i| (rounds[i].release_from_daa, rounds[i].deadline_exclusive_daa)))
    }

    pub(super) fn from_outer(bounds: [(u64, u64); 3]) -> io::Result<Self> {
        let make = |purpose: RecoveryPurpose| {
            let (first, end) = bounds[purpose.ordinal() as usize];
            PurposeWindows::for_round(purpose, first, end)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 split publication interval"))
        };
        Ok(Self([make(RecoveryPurpose::Exec)?, make(RecoveryPurpose::Panel)?, make(RecoveryPurpose::Role)?]))
    }

    pub fn permits(&self, purpose: RecoveryPurpose, service: Service, daa: u64) -> bool {
        self.round(purpose).accepts(service, daa)
    }

    /// The exact window for ordinary client preparation and paced publication.
    pub fn window(&self, purpose: RecoveryPurpose, service: Service) -> Option<Range<u64>> {
        self.round(purpose).window(service)
    }

    pub(super) fn round(&self, purpose: RecoveryPurpose) -> &PurposeWindows {
        &self.0[purpose.ordinal() as usize]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize)]
pub(super) struct PurposeWindows {
    start: u64,
    release_batch: u64,
    certificate: u64,
    handover: Option<u64>,
    end: u64,
}

impl PurposeWindows {
    /// Use the outer window of the authenticated RecoveryRound verbatim.
    /// Every duty has its own nonempty interval. DAA measures time, so this
    /// predicate alone cannot establish the number of selected blocks.
    pub(crate) fn for_round(purpose: RecoveryPurpose, release_from_daa: u64, deadline_exclusive_daa: u64) -> Option<Self> {
        let [exec_release, exec_cert, panel_release, panel_cert, role_release, role_cert, role_auth] = CUT_OFFSETS;
        let (release, cert, auth) = match purpose {
            RecoveryPurpose::Exec => (exec_release, exec_cert, None),
            RecoveryPurpose::Panel => (panel_release, panel_cert, None),
            RecoveryPurpose::Role => (role_release, role_cert, Some(role_auth)),
        };
        let release_batch = release_from_daa.checked_add(release)?;
        let certificate = release_from_daa.checked_add(cert)?;
        let handover = match auth {
            Some(offset) => Some(release_from_daa.checked_add(offset)?),
            None => None,
        };
        if release_from_daa >= release_batch
            || release_batch >= certificate
            || handover.is_some_and(|start| start <= certificate)
            || handover.unwrap_or(certificate) >= deadline_exclusive_daa
        {
            return None;
        }
        Some(Self { start: release_from_daa, release_batch, certificate, handover, end: deadline_exclusive_daa })
    }

    /// Use the same bounds for reservation charging and actual publication.
    /// The existing selected-ancestry, close, depth, funding and signature
    /// checks remain necessary for every carrier.
    pub(crate) fn window(&self, duty: Service) -> Option<Range<u64>> {
        match duty {
            Service::ShortFreeze => Some(self.start..self.release_batch),
            Service::Release => Some(self.release_batch..self.certificate),
            Service::Certificate => Some(self.certificate..self.handover.unwrap_or(self.end)),
            Service::Handover => Some(self.handover?..self.end),
        }
    }

    pub(crate) fn accepts(&self, duty: Service, daa: u64) -> bool {
        self.window(duty).is_some_and(|window| window.contains(&daa))
    }

    /// Feed each piece to both capacity sweep implementations. Taking the hull
    /// of phase seven would incorrectly re-charge the release interval.
    pub(crate) fn priced_windows(&self) -> impl Iterator<Item = (usize, Range<u64>)> + '_ {
        [Service::ShortFreeze, Service::Release, Service::Certificate, Service::Handover]
            .into_iter()
            .filter_map(|duty| self.window(duty).map(|window| (duty.stage(), window)))
    }
}

/// Necessary earliest-blue bound for a new EXEC assignment. At maximum DAA
/// progress an anchor at (blue, daa) still needs ceil(delta / step) selected
/// edges to reach a cut. Repeated DAA and skipped blue values remain legal.
/// Actual selected ancestry and publication are established by the native
/// freeze, batch, certificate, parent-carriage and Original validators.
pub(crate) fn exec_original_can_precede_panel(
    release_from_daa: u64,
    deadline_exclusive_daa: u64,
    anchor_blue: u64,
    anchor_daa: u64,
    exec_close_blue: u64,
    panel_close_blue: u64,
    max_daa_step: u64,
) -> bool {
    if max_daa_step == 0 || anchor_blue > exec_close_blue || anchor_daa >= release_from_daa {
        return false;
    }
    let Some(windows) = PurposeWindows::for_round(RecoveryPurpose::Exec, release_from_daa, deadline_exclusive_daa) else {
        return false;
    };
    let earliest_at = |daa: u64| u128::from(anchor_blue) + u128::from((daa - anchor_daa).div_ceil(max_daa_step));
    // The short-freeze candidate's parent is already three selected edges
    // beyond EXEC close. One more edge is required for the candidate itself.
    let freeze = (u128::from(exec_close_blue) + 4).max(earliest_at(windows.start));
    let batch = (freeze + 1).max(earliest_at(windows.release_batch));
    let certificate = (batch + 1).max(earliest_at(windows.certificate));
    certificate + 2 < u128::from(panel_close_blue)
}

#[cfg(test)]
mod tests {
    use super::RecoveryPurpose::*;
    use super::Service::*;
    use super::*;

    #[test]
    fn signed_outer_windows_are_partitioned_exactly_once() {
        for (purpose, first, end, expected) in [
            (Exec, 2163, 2184, vec![(7, 2163..2166), (6, 2166..2173), (7, 2173..2184)]),
            (Panel, 2189, 2213, vec![(7, 2189..2192), (6, 2192..2201), (7, 2201..2213)]),
            (Role, 2277, 2309, vec![(7, 2277..2280), (6, 2280..2288), (7, 2288..2298), (7, 2298..2309)]),
        ] {
            let terms = PurposeWindows::for_round(purpose, first, end).unwrap();
            assert_eq!(terms.priced_windows().collect::<Vec<_>>(), expected);
            for at in first - 1..=end {
                let duties = [ShortFreeze, Release, Certificate, Handover];
                let n = duties.into_iter().filter(|&duty| terms.accepts(duty, at)).count();
                assert_eq!(n, usize::from((first..end).contains(&at)));
            }
        }
    }

    #[test]
    fn rejects_empty_or_overflowed_subwindows() {
        for (purpose, last_cut) in [(Exec, 10), (Panel, 12), (Role, 21)] {
            let first = 173;
            assert!(PurposeWindows::for_round(purpose, first, first - 1).is_none());
            assert!(PurposeWindows::for_round(purpose, first, first + last_cut).is_none());
            assert!(PurposeWindows::for_round(purpose, first, first + last_cut + 1).is_some());
            assert!(PurposeWindows::for_round(purpose, u64::MAX - last_cut, u64::MAX).is_none());
            assert!(PurposeWindows::for_round(purpose, u64::MAX - 1, u64::MAX).is_none());
        }
    }

    #[test]
    fn release_and_terminal_publications_cannot_exchange_their_turns() {
        let windows = PurposeWindows::for_round(Role, 2277, 2309).unwrap();
        assert!(!windows.accepts(ShortFreeze, 2280));
        assert!(windows.accepts(Release, 2280));
        assert!(!windows.accepts(Certificate, 2280));
        assert!(!windows.accepts(Release, 2288));
        assert!(windows.accepts(Certificate, 2288));
        assert!(!windows.accepts(Handover, 2297));
        assert!(windows.accepts(Handover, 2298));
        assert!(!windows.accepts(Certificate, 2298));
        for purpose in [Exec, Panel] {
            let other = PurposeWindows::for_round(purpose, 2277, 2309).unwrap();
            assert!(other.window(Handover).is_none());
        }
    }

    #[test]
    fn translation_uses_each_rounds_own_signed_release_and_end() {
        // The old templates are input shapes only. Activation must be selected
        // by the independently authenticated generation, never by these DAAs.
        for stride in [0, 340, 680, 1020] {
            let terms = PurposeWindows::for_round(Exec, 2163 + stride, 2184 + stride).unwrap();
            assert_eq!(terms.window(Release).unwrap(), 2166 + stride..2173 + stride);
            assert_eq!(terms.window(Certificate).unwrap(), 2173 + stride..2184 + stride);
        }
    }

    #[test]
    fn earliest_original_respects_both_clocks_and_native_dependency_edges() {
        assert!(exec_original_can_precede_panel(2163, 2184, 3942, 1970, 4322, 4370, 10));
        // Even with DAA already near release, close->freeze->batch->cert->
        // observing header->Original is at least eight selected edges.
        assert!(!exec_original_can_precede_panel(110, 131, 100, 109, 100, 108, 10));
        assert!(exec_original_can_precede_panel(110, 131, 100, 109, 100, 109, 10));
        // At step one, the delayed certificate cannot precede DAA 120.
        assert!(!exec_original_can_precede_panel(110, 131, 100, 100, 100, 122, 1));
        assert!(exec_original_can_precede_panel(110, 131, 100, 100, 100, 123, 1));
        assert!(!exec_original_can_precede_panel(110, 131, 101, 100, 100, 123, 1));
        assert!(!exec_original_can_precede_panel(110, 131, 100, 110, 100, 123, 1));
        assert!(!exec_original_can_precede_panel(110, 131, 100, 100, 100, 123, 0));
        assert!(!exec_original_can_precede_panel(110, 131, u64::MAX - 5, 100, u64::MAX - 4, u64::MAX, 10));
    }
}
