//! Reversible observation state, kept separate from immutable signing locks.
use super::{bad, digest};
use kaspa_consensus_core::{
    Hash64,
    palw_fast_worker_v1::final_gap::{FinalGapIssueV1, FinalGapReportV1},
};
use serde::Serialize;
use std::{
    io::{self, Write},
    path::Path,
};
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stage {
    WaitingForPolicy,
    WaitingForAuthority,
    Preparing,
    ProvisionalApproval,
    PublicWindow,
    PendingCase,
    SettlementPending,
    Settled,
    Unsuccessful,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Observation {
    version: u16,
    selected_tip: Hash64,
    import_epoch: u64,
    stage: Stage,
    reason: String,
    archive_capacity_available: bool,
    new_work_admission: bool,
    winner_average_target_ms: u64,
    final_gap_evidence: &'static str,
    final_gap: FinalGapReportV1,
}
impl Observation {
    pub fn with_admission(mut self, allowed: bool) -> Self {
        self.archive_capacity_available = allowed;
        self
    }
    pub fn waiting(tip: Hash64, epoch: u64, policy: bool, why: impl std::fmt::Display) -> Self {
        Self {
            version: 1,
            selected_tip: tip,
            import_epoch: epoch,
            stage: if policy { Stage::WaitingForPolicy } else { Stage::WaitingForAuthority },
            reason: why.to_string(),
            archive_capacity_available: false,
            new_work_admission: false,
            winner_average_target_ms: 600000,
            final_gap_evidence: "not_observed",
            final_gap: FinalGapReportV1::not_observed(FinalGapIssueV1::NativeFinalSourceUnavailable),
        }
    }
}
pub(super) fn save(root: &Path, row: &Observation, previous: &mut Option<Hash64>) -> io::Result<()> {
    let bytes = serde_json::to_vec(row)?;
    let id = digest(&bytes);
    if *previous == Some(id) {
        return Ok(());
    }
    if bytes.len() > 8192 {
        return Err(bad("resident observation exceeds bounded extent"));
    }
    let path = root.join("fast-cycle-progress.json");
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if !meta.is_file() {
            return Err(bad("invalid resident observation file"));
        }
    }
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(&path).map_err(|e| e.error)?;
    std::fs::File::open(root)?.sync_all()?;
    *previous = Some(id);
    Ok(())
}
