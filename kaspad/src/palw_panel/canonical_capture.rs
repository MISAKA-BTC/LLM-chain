//! Bounded originals from the normal signed canonical FreePrompt carrier.
//! Each slot survives restarts and remains consumed across an ambiguous submission.
use kaspa_consensus_core::{
    Hash64,
    palw_state_v2::{PalwClaimPhaseV2, PalwClaimSourceV2},
    tx::Transaction,
};
use kaspa_consensusmanager::ConsensusProxy;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

fn original_due(age: Duration, source: &PalwClaimSourceV2, phase: &PalwClaimPhaseV2) -> bool {
    matches!(source, PalwClaimSourceV2::FreePrompt { .. })
        && crate::palw_producer::retained_capture_prune_due_v1(Some(age), Some((source, phase)), Duration::MAX)
}

pub(super) fn next_slot(root: &Path, session: &ConsensusProxy) -> Result<PathBuf, String> {
    let earlier = root.join("earlier");
    let held = root.join("held");
    let decide = || -> Result<_, Box<dyn std::error::Error>> {
        if held.try_exists()? {
            return Err("both canonical capture slots are reserved".into());
        }
        if !earlier.try_exists()? {
            return Ok(earlier);
        }
        if !root.join("held-requested").try_exists()? {
            return Err("waiting for late capture request".into());
        }
        let id: Hash64 = fs::read_to_string(earlier.join("claim"))?.parse()?;
        let age = fs::metadata(earlier.join(format!("{id}.material")))?.modified()?.elapsed()?;
        let released = session.with_consensus_api_v1(|api| -> Result<bool, String> {
            Ok(api.palw_derived_artifacts_v1(id).is_some_and(|(row, _, _)| original_due(age, &row.source, &row.phase))
                && !api.palw_material_retention_owed_v1(id)?
                && !api.palw_material_gc_pinned_v1(id)?)
        })?;
        if !released {
            return Err("earlier canonical capture awaits acceptance and release".into());
        }
        Ok(held)
    };
    decide().map_err(|e| e.to_string())
}

pub(super) fn stage(slot: &Path, retention: &Path, id: Hash64, tx: &Transaction, bytes: &[u8]) -> io::Result<()> {
    let root = slot.parent().unwrap();
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(root.join("writer.lock"))?;
    lock.try_lock().map_err(io::Error::other)?;
    if slot.try_exists()? {
        return Err(io::Error::other("canonical capture slot already consumed"));
    }
    if !bytes.starts_with(b"FPC1") || bytes.len() > 64 << 20 {
        return Err(io::Error::other("canonical capture is outside the fixture's FPC1 size bound"));
    }
    let signed = serde_json::to_vec(&serde_json::json!({"id":tx.id(), "transaction":kaspa_rpc_core::RpcTransaction::from(tx)}))?;
    let _space = kaspa_utils::storage_budget::reserve_global(
        kaspa_utils::storage_budget::StorageCategory::PalwRetained,
        (bytes.len() + signed.len()) as u64,
    )
    .map_err(|why| io::Error::other(format!("canonical capture reservation: {why:?}")))?;
    // A pending directory has never escaped to submission. Only this writer
    // can own it and only the atomic rename publishes its complete contents.
    let pending = root.join(".canonical-pending");
    if pending.try_exists()? {
        fs::remove_dir_all(&pending)?;
    }
    fs::create_dir(&pending)?;
    let write = |name: &str, data: &[u8]| -> io::Result<()> {
        let mut file = fs::File::create_new(pending.join(name))?;
        file.write_all(data)?;
        file.sync_all()
    };
    write(&format!("{id}.material"), bytes)?;
    write("signed-transaction.json", &signed)?;
    write("claim", id.to_string().as_bytes())?;
    fs::File::open(&pending)?.sync_all()?;
    fs::rename(pending, slot)?;
    fs::File::open(root)?.sync_all()?;
    fs::create_dir_all(retention)?;
    let original = crate::palw_producer::palw_retained_material_path(retention, &id);
    fs::hard_link(slot.join(format!("{id}.material")), original)?;
    fs::File::open(retention)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_capture_waits_for_first_original_to_be_collectible() {
        let source = PalwClaimSourceV2::FreePrompt { quanta: 8, spent: Default::default() };
        let settled = PalwClaimPhaseV2::Final { final_daa: 1 };
        let horizon = Duration::from_secs(48 * 3600);
        assert!(!original_due(horizon - Duration::from_secs(1), &source, &settled));
        assert!(!original_due(horizon, &source, &PalwClaimPhaseV2::Provisional));
        assert!(original_due(horizon, &source, &settled));
        assert!(!original_due(horizon, &PalwClaimSourceV2::Attempt, &settled));
    }
}
