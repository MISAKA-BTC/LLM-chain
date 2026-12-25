//! Final-gap diagnostics, not a maximum-gap promise or a consensus clock. The independent observer adapter
//! authenticates its own evidence; the resident minimal profile has neither that
//! adapter nor a native Final source and must report NotObserved.
use crate::{Hash64, api::ConsensusApi};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, io};

pub const WINNER_AVERAGE_TARGET_MS: u64 = 600_000;
const RECENT_CLAIMS: usize = 64;
const DEDUP_WORDS: usize = 1024;

/// Shared SDK/CLI DTO, not a proof of observer independence. The recording
/// adapter must authenticate the observer and referenced artifact separately.
/// This reducer introduces no observer signature or consensus-clock rule.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndependentObservationEnvelopeV1 {
    pub observer: Hash64,
    pub run: Hash64,
    pub sequence: u64,
    pub started_wall_ms: u64,
    pub observed_wall_ms: u64,
    /// Milliseconds elapsed since this same observer run began at zero. The
    /// evidence recorder must reconcile this with the immutable wall origin:
    /// started_wall_ms + monotonic_ms == observed_wall_ms, with no overflow.
    /// This local DTO currently has no adopted tolerance for discordant clocks;
    /// an adapter must not synthesize/round conflicting evidence into agreement.
    pub monotonic_ms: u64,
    pub selected_tip: Hash64,
    pub evidence: Hash64,
}
/// Checked observer-run elapsed time, separate from any consensus clock.
#[derive(Clone, Copy)]
struct RunElapsedMs(u64);
impl IndependentObservationEnvelopeV1 {
    fn checked_elapsed(&self) -> Result<RunElapsedMs, FinalGapIssueV1> {
        if self.started_wall_ms.checked_add(self.monotonic_ms) != Some(self.observed_wall_ms) {
            return Err(FinalGapIssueV1::ClockEvidenceMismatch);
        }
        Ok(RunElapsedMs(self.monotonic_ms))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinalGapStatusV1 {
    NotObserved,
    Observing,
    Completed,
    Invalid,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinalGapIssueV1 {
    NativeFinalSourceUnavailable,
    IndependentClockEvidenceUnavailable,
    ClockEvidenceMismatch,
    ClockWentBackwards,
    ObserverInterrupted,
    ObserverStopped,
    SelectedBranchChanged,
    NativeSelectionMismatch,
    DedupHistoryUncertain,
    NoNativeFinalObserved,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinalGapReportV1 {
    pub version: u16,
    pub status: FinalGapStatusV1,
    pub reason: Option<FinalGapIssueV1>,
    pub observed_final_count: u64,
    pub duplicate_count: u64,
    pub invalid_observation_count: u64,
    pub reorg_count: u64,
    pub initial_wait_ms: Option<u64>,
    pub max_adjacent_gap_ms: Option<u64>,
    pub trailing_silence_ms: Option<u64>,
    pub maximum_gap_ms: Option<u64>,
    pub last_selected_tip: Option<Hash64>,
    pub last_evidence: Option<Hash64>,
}
impl FinalGapReportV1 {
    pub fn not_observed(reason: FinalGapIssueV1) -> Self {
        Self {
            version: 2,
            status: FinalGapStatusV1::NotObserved,
            reason: Some(reason),
            observed_final_count: 0,
            duplicate_count: 0,
            invalid_observation_count: 0,
            reorg_count: 0,
            initial_wait_ms: None,
            max_adjacent_gap_ms: None,
            trailing_silence_ms: None,
            maximum_gap_ms: None,
            last_selected_tip: None,
            last_evidence: None,
        }
    }
}

/// No public constructor, fields, Deserialize, or caller-supplied Final flag.
/// Only the native source adapter below creates this authority-bearing value.
#[derive(Clone, Debug)]
pub struct ActualNativeFinalObservationV1 {
    claim: Hash64,
    accepted_block: Hash64,
    accepted_blue: u64,
    selected_tip: Hash64,
    import_epoch: u64,
}
#[derive(Clone, Debug)]
pub struct NativeSelectionObservationV1 {
    tip: Hash64,
    import_epoch: u64,
    previous: Option<Hash64>,
    extends_previous: bool,
}
pub fn native_selection(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    previous: Option<Hash64>,
) -> io::Result<NativeSelectionObservationV1> {
    super::current(native, tip, epoch)?;
    let extends_previous = match previous {
        Some(parent) => native.is_chain_ancestor_of(parent, tip).map_err(io::Error::other)?,
        None => true,
    };
    super::current(native, tip, epoch)?;
    Ok(NativeSelectionObservationV1 { tip, import_epoch: epoch, previous, extends_previous })
}

fn require_live_source(tip: Hash64, accepted_block: Hash64) -> io::Result<()> {
    if accepted_block != tip {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "historical Final receipt is not a live acceptance observation"));
    }
    Ok(())
}

/// Existing public FOW1 Final only. The receipt must FIRST appear in this
/// selected block's native state at its exact DAA. Approval, a Court terminal,
/// a heartbeat repeating an older row and minimal-profile receipts do not count.
pub fn legacy_native_final(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    accepted_block: Hash64,
    subject: Hash64,
    claim: Hash64,
) -> io::Result<Option<ActualNativeFinalObservationV1>> {
    require_live_source(tip, accepted_block)?;
    super::current(native, tip, epoch)?;
    if claim == Hash64::default()
        || subject == Hash64::default()
        || !native.is_chain_ancestor_of(accepted_block, tip).map_err(io::Error::other)?
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Final source is outside the selected branch"));
    }
    let parent = native.get_selected_parent_hash(accepted_block).map_err(io::Error::other)?;
    let mut prior = None;
    native.palw_tb1_read_schedule_state(tip, parent, &mut |state| {
        if prior.is_some() || state.last_point().is_none_or(|p| p.block != parent) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Final parent reader disagrees"));
        }
        prior = Some(state.fow1_public_final_receipt(&subject.as_bytes()).is_some());
        Ok(())
    })?;
    if prior != Some(false) {
        return if prior == Some(true) { Ok(None) } else { Err(io::ErrorKind::WouldBlock.into()) };
    }
    let mut seen = false;
    let mut result = None;
    native.palw_tb1_read_schedule_state(tip, accepted_block, &mut |state| {
        if seen {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Final source callback repeated"));
        }
        seen = true;
        let point = state
            .last_point()
            .filter(|p| p.block == accepted_block)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Final source point differs"))?;
        if state.fast_final_contract_exists(claim)? {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "minimal-profile native Final source is unavailable"));
        }
        let Some(receipt) = state.fow1_public_final_receipt(&subject.as_bytes()) else {
            return Ok(());
        };
        if receipt.claim != claim || receipt.final_daa != point.daa_score || state.qf1_original_receipt(claim).is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Final receipt differs from its first accepted source"));
        }
        result = Some(ActualNativeFinalObservationV1 {
            claim,
            accepted_block,
            accepted_blue: point.blue_score,
            selected_tip: tip,
            import_epoch: epoch,
        });
        Ok(())
    })?;
    super::current(native, tip, epoch)?;
    if !seen {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(result)
}

/// Bounded state: 64 recent claims plus an 8 KiB no-deletion filter. A possible
/// filter collision invalidates the observation; it never manufactures a new
/// Final. No historical event payloads or forever-growing identity set are kept.
pub struct FinalGapMonitorV1 {
    report: FinalGapReportV1,
    last_clock: Option<IndependentObservationEnvelopeV1>,
    boundary_elapsed: Option<RunElapsedMs>,
    last_native_blue: Option<u64>,
    last_native_block: Option<Hash64>,
    recent: VecDeque<Hash64>,
    seen: [u64; DEDUP_WORDS],
    finished: bool,
}
impl Default for FinalGapMonitorV1 {
    fn default() -> Self {
        Self {
            report: FinalGapReportV1::not_observed(FinalGapIssueV1::IndependentClockEvidenceUnavailable),
            last_clock: None,
            boundary_elapsed: None,
            last_native_blue: None,
            last_native_block: None,
            recent: VecDeque::new(),
            seen: [0; DEDUP_WORDS],
            finished: false,
        }
    }
}
impl FinalGapMonitorV1 {
    pub fn report(&self) -> &FinalGapReportV1 {
        &self.report
    }
    fn invalid(&mut self, issue: FinalGapIssueV1) {
        self.report.status = FinalGapStatusV1::Invalid;
        self.report.reason = Some(issue);
        self.report.invalid_observation_count = self.report.invalid_observation_count.saturating_add(1);
    }
    fn age(&mut self, now: RunElapsedMs) {
        let Some(start) = self.boundary_elapsed else {
            return;
        };
        let Some(gap) = now.0.checked_sub(start.0) else {
            self.invalid(FinalGapIssueV1::ClockWentBackwards);
            return;
        };
        if self.report.observed_final_count == 0 {
            self.report.initial_wait_ms = Some(gap);
        }
        self.report.trailing_silence_ms = Some(gap);
        self.report.maximum_gap_ms = Some(self.report.maximum_gap_ms.unwrap_or(0).max(gap));
    }
    fn seen_claim(&mut self, claim: Hash64) -> bool {
        if self.recent.contains(&claim) {
            self.report.duplicate_count = self.report.duplicate_count.saturating_add(1);
            return true;
        }
        // Mix the entire identifier. Taking four words directly ignores the
        // last 32 bytes and treats distinct suffixes as the same observation.
        use sha3::{Digest, Sha3_256};
        let bytes = Sha3_256::digest(claim.as_byte_slice());
        let positions: [usize; 4] = std::array::from_fn(|i| {
            (u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().expect("fixed digest")) % (DEDUP_WORDS as u64 * 64)) as usize
        });
        if positions.iter().all(|p| self.seen[*p / 64] & (1u64 << (*p % 64)) != 0) {
            self.invalid(FinalGapIssueV1::DedupHistoryUncertain);
            return true;
        }
        for p in positions {
            self.seen[p / 64] |= 1u64 << (p % 64);
        }
        if self.recent.len() == RECENT_CLAIMS {
            self.recent.pop_front();
        }
        self.recent.push_back(claim);
        false
    }
    /// The envelope must come from the independent evidence recorder, never a
    /// consensus timestamp. This reducer alone does not authenticate a clock.
    pub fn observe(
        &mut self,
        clock: &IndependentObservationEnvelopeV1,
        selected: &NativeSelectionObservationV1,
        finality: Option<&ActualNativeFinalObservationV1>,
    ) {
        self.observe_finals(clock, selected, finality.map_or(&[][..], std::slice::from_ref));
    }
    /// Record every distinct native Final first accepted in the same selected
    /// block against one independent clock sample. Multiple winners must not be
    /// collapsed into one event or require a fabricated later observation time.
    pub fn observe_finals(
        &mut self,
        clock: &IndependentObservationEnvelopeV1,
        selected: &NativeSelectionObservationV1,
        finalities: &[ActualNativeFinalObservationV1],
    ) {
        if self.finished {
            self.invalid(FinalGapIssueV1::ObserverInterrupted);
            return;
        }
        if clock.observer == Hash64::default()
            || clock.run == Hash64::default()
            || clock.evidence == Hash64::default()
            || clock.selected_tip != selected.tip
            || clock.observed_wall_ms < clock.started_wall_ms
        {
            self.invalid(FinalGapIssueV1::ClockEvidenceMismatch);
            return;
        }
        let elapsed = match clock.checked_elapsed() {
            Ok(elapsed) => elapsed,
            Err(issue) => {
                self.invalid(issue);
                return;
            }
        };
        if let Some(previous) = &self.last_clock {
            if clock.observed_wall_ms < previous.observed_wall_ms || clock.monotonic_ms < previous.monotonic_ms {
                self.invalid(FinalGapIssueV1::ClockWentBackwards);
                return;
            }
            if clock.observer != previous.observer
                || clock.run != previous.run
                || clock.started_wall_ms != previous.started_wall_ms
                || previous.sequence.checked_add(1) != Some(clock.sequence)
            {
                self.invalid(FinalGapIssueV1::ObserverInterrupted);
            }
            if selected.previous != self.report.last_selected_tip {
                self.invalid(FinalGapIssueV1::NativeSelectionMismatch);
            }
        } else {
            self.boundary_elapsed = Some(RunElapsedMs(0));
            if self.report.status != FinalGapStatusV1::Invalid {
                self.report.status = FinalGapStatusV1::Observing;
                self.report.reason = None;
            }
        }
        if !selected.extends_previous {
            self.report.reorg_count = self.report.reorg_count.saturating_add(1);
            self.invalid(FinalGapIssueV1::SelectedBranchChanged);
        }
        self.age(elapsed);
        for finality in finalities {
            if finality.selected_tip != selected.tip
                || finality.import_epoch != selected.import_epoch
                || finality.accepted_block == Hash64::default()
            {
                self.invalid(FinalGapIssueV1::NativeSelectionMismatch);
            } else if self.last_native_blue.is_some_and(|blue| finality.accepted_blue < blue) {
                // A prior accepted source replay cannot reset trailing silence.
                self.report.duplicate_count = self.report.duplicate_count.saturating_add(1);
            } else if self.last_native_blue == Some(finality.accepted_blue)
                && self.last_native_block != Some(finality.accepted_block)
            {
                self.invalid(FinalGapIssueV1::NativeSelectionMismatch);
            } else if !self.seen_claim(finality.claim) {
                if self.report.observed_final_count > 0 {
                    let gap = elapsed.0 - self.boundary_elapsed.expect("initialized elapsed boundary").0;
                    self.report.max_adjacent_gap_ms = Some(self.report.max_adjacent_gap_ms.unwrap_or(0).max(gap));
                }
                self.last_native_blue = Some(finality.accepted_blue);
                self.last_native_block = Some(finality.accepted_block);
                self.report.observed_final_count = self.report.observed_final_count.saturating_add(1);
                self.boundary_elapsed = Some(elapsed);
                self.report.trailing_silence_ms = Some(0);
            }
        }
        self.last_clock = Some(clock.clone());
        self.report.last_selected_tip = Some(selected.tip);
        self.report.last_evidence = Some(clock.evidence);
    }
    /// Missing observation time cannot be filled with backdated native receipts.
    /// The trial's previous maxima and failures remain sticky.
    pub fn stopped(&mut self, clock: &IndependentObservationEnvelopeV1, selected: &NativeSelectionObservationV1) {
        self.observe(clock, selected, None);
        self.invalid(FinalGapIssueV1::ObserverStopped);
    }
    /// Includes trailing silence. Completed means the evidence interval closed,
    /// not that a Final timing SLA passed. There is no 600-second Final limit.
    /// This alone is not the seven-day duration,
    /// required cycle count, funding, replay, or archive acceptance verdict.
    pub fn finish(&mut self, clock: &IndependentObservationEnvelopeV1, selected: &NativeSelectionObservationV1) {
        self.observe(clock, selected, None);
        self.finished = true;
        if self.report.status == FinalGapStatusV1::NotObserved {
            return;
        }
        if self.report.observed_final_count == 0 {
            self.invalid(FinalGapIssueV1::NoNativeFinalObserved);
        }
        if self.report.status == FinalGapStatusV1::Observing {
            self.report.status = FinalGapStatusV1::Completed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn clock(n: u64, ms: u64) -> IndependentObservationEnvelopeV1 {
        IndependentObservationEnvelopeV1 {
            observer: h(2),
            run: h(3),
            sequence: n,
            started_wall_ms: 0,
            observed_wall_ms: ms,
            monotonic_ms: ms,
            selected_tip: h(n + 10),
            evidence: h(n + 1000),
        }
    }
    fn selection(n: u64) -> NativeSelectionObservationV1 {
        NativeSelectionObservationV1 { tip: h(n + 10), import_epoch: 1, previous: (n > 0).then(|| h(n + 9)), extends_previous: true }
    }
    fn event(n: u64, claim: u64) -> ActualNativeFinalObservationV1 {
        ActualNativeFinalObservationV1 {
            claim: h(claim),
            accepted_block: h(n + 20),
            accepted_blue: n + 1,
            selected_tip: h(n + 10),
            import_epoch: 1,
        }
    }
    #[test]
    fn historical_receipt_cannot_reset_the_gap_at_current_wall_time() {
        let mut m = FinalGapMonitorV1::default();
        m.observe(&clock(0, 1), &selection(0), Some(&event(0, 101)));
        // Even a genuine first-acceptance receipt from an earlier selected
        // block is not a new event when read against a later selected tip.
        let current = clock(1, 600_002);
        assert_eq!(require_live_source(current.selected_tip, h(10)).unwrap_err().kind(), io::ErrorKind::Unsupported);
        m.observe(&current, &selection(1), None);
        assert_eq!(m.report().observed_final_count, 1);
        assert_eq!(m.report().trailing_silence_ms, Some(600_001));
        assert!(require_live_source(current.selected_tip, current.selected_tip).is_ok());
    }

    #[test]
    fn distinct_finals_in_one_native_block_are_counted_once_each() {
        let mut m = FinalGapMonitorV1::default();
        let first = event(0, 101);
        let second = event(0, 102);
        m.observe_finals(&clock(0, 600_000), &selection(0), &[first.clone(), second.clone(), first]);
        assert_eq!(m.report().observed_final_count, 2);
        assert_eq!(m.report().duplicate_count, 1);
        assert_eq!(m.report().initial_wait_ms, Some(600_000));
        assert_eq!(m.report().max_adjacent_gap_ms, Some(0));
        assert_eq!(m.report().status, FinalGapStatusV1::Observing);
        // A retained duplicate in a later sample cannot hide trailing silence.
        let mut current = second;
        current.selected_tip = selection(1).tip;
        m.observe(&clock(1, 600_100), &selection(1), Some(&current));
        assert_eq!(m.report().observed_final_count, 2);
        assert_eq!(m.report().duplicate_count, 2);
        assert_eq!(m.report().trailing_silence_ms, Some(100));
    }

    #[test]
    fn same_blue_score_cannot_substitute_another_native_source() {
        let mut m = FinalGapMonitorV1::default();
        m.observe(&clock(0, 1), &selection(0), Some(&event(0, 101)));
        let mut another = event(1, 102);
        another.accepted_blue = 1;
        m.observe(&clock(1, 2), &selection(1), Some(&another));
        assert_eq!(m.report().observed_final_count, 1);
        assert_eq!(m.report().reason, Some(FinalGapIssueV1::NativeSelectionMismatch));
    }

    #[test]
    fn wall_and_run_elapsed_must_agree_before_any_success() {
        // Each tuple is (name, wall origin, later wall, later elapsed, verdict).
        let origin = 10_000;
        let cases = [
            ("wall stopped", origin, origin + 1, 600_002, FinalGapStatusV1::Invalid),
            ("wall delayed", origin, origin + 100, 600_002, FinalGapStatusV1::Invalid),
            ("monotonic stopped", origin, origin + 600_002, 1, FinalGapStatusV1::Invalid),
            ("nonzero origin exact limit", origin, origin + 600_001, 600_001, FinalGapStatusV1::Completed),
            ("nonzero origin one ms over", origin, origin + 600_002, 600_002, FinalGapStatusV1::Completed),
            ("origin addition overflow", u64::MAX - 1, u64::MAX, 2, FinalGapStatusV1::Invalid),
        ];
        for (name, origin, wall, elapsed, expected) in cases {
            let mut m = FinalGapMonitorV1::default();
            let mut first = clock(0, 1);
            first.started_wall_ms = origin;
            first.observed_wall_ms = origin + 1;
            m.observe(&first, &selection(0), Some(&event(0, 101)));
            let mut later = clock(1, elapsed);
            later.started_wall_ms = origin;
            later.observed_wall_ms = wall;
            m.finish(&later, &selection(1));
            assert_eq!(m.report().status, expected, "{name}");
            assert_eq!(m.report().observed_final_count, 1, "{name}");
            if expected == FinalGapStatusV1::Invalid {
                assert_eq!(m.report().reason, Some(FinalGapIssueV1::ClockEvidenceMismatch), "{name}");
            } else {
                assert_eq!(m.report().trailing_silence_ms, Some(elapsed - 1), "{name}");
            }
        }
    }

    #[test]
    fn initial_adjacent_and_trailing_diagnostics_are_included() {
        let mut m = FinalGapMonitorV1::default();
        m.observe(&clock(0, 600_000), &selection(0), Some(&event(0, 101)));
        m.observe(&clock(1, 1_200_000), &selection(1), Some(&event(1, 102)));
        m.finish(&clock(2, 1_800_000), &selection(2));
        assert_eq!(m.report().status, FinalGapStatusV1::Completed);
        assert_eq!(m.report().initial_wait_ms, Some(600_000));
        assert_eq!(m.report().max_adjacent_gap_ms, Some(600_000));
        assert_eq!(m.report().trailing_silence_ms, Some(600_000));
    }
    #[test]
    fn final_gap_over_600_seconds_is_diagnostic_not_a_failed_trial() {
        let mut m = FinalGapMonitorV1::default();
        m.observe(&clock(0, 600_001), &selection(0), Some(&event(0, 101)));
        m.observe(&clock(1, 1_200_002), &selection(1), Some(&event(1, 102)));
        m.finish(&clock(2, 1_800_003), &selection(2));
        assert_eq!(m.report().status, FinalGapStatusV1::Completed);
        assert_eq!(m.report().maximum_gap_ms, Some(600_001));
    }
    #[test]
    fn repeated_claim_or_old_source_never_resets_silence() {
        let mut m = FinalGapMonitorV1::default();
        m.observe(&clock(0, 1), &selection(0), Some(&event(0, 101)));
        m.observe(&clock(1, 500_000), &selection(1), Some(&event(1, 101)));
        let mut old = event(2, 102);
        old.accepted_blue = 0; // Earlier than the first observed acceptance.
        m.observe(&clock(2, 600_002), &selection(2), Some(&old));
        assert_eq!(m.report().observed_final_count, 1);
        assert_eq!(m.report().duplicate_count, 2);
        assert_eq!(m.report().maximum_gap_ms, Some(600_001));
    }
    #[test]
    fn backward_clock_reorg_and_observer_stop_cannot_be_success() {
        let mut m = FinalGapMonitorV1::default();
        m.observe(&clock(0, 100), &selection(0), Some(&event(0, 101)));
        m.observe(&clock(1, 99), &selection(1), None);
        assert_eq!(m.report().reason, Some(FinalGapIssueV1::ClockWentBackwards));
        let mut fork = selection(1);
        fork.extends_previous = false;
        m.stopped(&clock(1, 600_101), &fork);
        assert_eq!(m.report().reorg_count, 1);
        m.finish(&clock(2, 600_102), &selection(2));
        assert_eq!(m.report().status, FinalGapStatusV1::Invalid);
    }
    #[test]
    fn no_clock_is_not_observed_and_skipped_samples_invalidate() {
        let m = FinalGapMonitorV1::default();
        assert_eq!(m.report().status, FinalGapStatusV1::NotObserved);
        let mut m = FinalGapMonitorV1::default();
        m.observe(&clock(0, 1), &selection(0), Some(&event(0, 101)));
        m.observe(&clock(2, 10), &selection(2), Some(&event(2, 102)));
        assert_eq!(m.report().status, FinalGapStatusV1::Invalid);
        assert!(m.report().invalid_observation_count > 0);
    }
    #[test]
    fn bounded_history_never_reclassifies_an_evicted_claim_as_new() {
        let mut m = FinalGapMonitorV1::default();
        for n in 0..128 {
            m.observe(&clock(n, n * 1000), &selection(n), Some(&event(n, n + 500)));
        }
        assert!(m.recent.len() <= RECENT_CLAIMS);
        assert_eq!(m.seen.len(), DEDUP_WORDS);
        assert_eq!(m.report().status, FinalGapStatusV1::Observing);
        assert_eq!(m.report().observed_final_count, 128);
        let count = m.report().observed_final_count;
        m.observe(&clock(128, 128_000), &selection(128), Some(&event(128, 500)));
        assert_eq!(m.report().observed_final_count, count);
        assert_eq!(m.report().status, FinalGapStatusV1::Invalid);
        assert_eq!(m.report().reason, Some(FinalGapIssueV1::DedupHistoryUncertain));
    }
}
