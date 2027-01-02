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
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

fn original_due(horizon: Duration, age: Duration, source: &PalwClaimSourceV2, phase: &PalwClaimPhaseV2) -> bool {
    matches!(source, PalwClaimSourceV2::FreePrompt { .. })
        && crate::palw_producer::capture_due_with_horizons(Some(age), Some((source, phase)), Duration::MAX, horizon)
}

/// Restore the serving name of accepted originals on restart. A completed
/// slot alone says nothing about whether the janitor already released it.
pub(super) fn recover_serving_links(root: &Path, retention: &Path, session: &ConsensusProxy, horizon: Duration) -> Result<(), String> {
    recover_links_if(root, retention, |id, age| {
        session.with_consensus_api_v1(|api| {
            if api.palw_material_gc_pinned_v1(id)? || api.palw_material_retention_owed_v1(id)? {
                return Ok(true);
            }
            Ok(api.palw_derived_artifacts_v1(id).is_some_and(|(row, _, _)| {
                matches!(row.source, PalwClaimSourceV2::FreePrompt { .. }) && !original_due(horizon, age, &row.source, &row.phase)
            }))
        })
    })
    .map_err(|err| err.to_string())
}

fn recover_links_if(
    root: &Path,
    retention: &Path,
    required: impl Fn(Hash64, Duration) -> Result<bool, String>,
) -> Result<(), Box<dyn std::error::Error>> {
    for name in ["held", "earlier"] {
        let slot = root.join(name);
        if !slot.try_exists()? {
            continue;
        }
        let id: Hash64 = fs::read_to_string(slot.join("claim"))?.parse()?;
        let _publish = crate::palw_retention::pin_attempt_publication(id);
        let target = crate::palw_producer::palw_retained_material_path(retention, &id);
        if target.try_exists()? {
            continue;
        }
        let source = slot.join(format!("{id}.material"));
        let meta = fs::symlink_metadata(&source)?;
        if !meta.is_file() || !(5..=64 << 20).contains(&meta.len()) {
            return Err("invalid canonical capture in restart slot".into());
        }
        if !required(id, meta.modified()?.elapsed()?)? {
            continue;
        }
        let mut magic = [0; 4];
        fs::File::open(&source)?.read_exact(&mut magic)?;
        if &magic != b"FPC1" {
            return Err("invalid canonical capture header".into());
        }
        fs::create_dir_all(retention)?;
        match fs::hard_link(source, target) {
            Ok(()) => fs::File::open(retention)?.sync_all()?,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => (),
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

pub(super) fn next_slot(
    root: &Path,
    session: &ConsensusProxy,
    params: &kaspa_consensus_core::config::params::Params,
) -> Result<PathBuf, String> {
    let earlier = root.join("earlier");
    let held = root.join("held");
    let horizon = crate::palw_producer::free_prompt_horizon(params);
    let decide = || -> Result<_, Box<dyn std::error::Error>> {
        if held.try_exists()? {
            return Err("both canonical capture slots are reserved".into());
        }
        if !earlier.try_exists()? {
            if params.private_paid_qf1_fast() && !root.join("earlier-requested").try_exists()? {
                return Err("waiting for completed fast material cycles".into());
            }
            return Ok(earlier);
        }
        if !root.join("held-requested").try_exists()? {
            return Err("waiting for late capture request".into());
        }
        let id: Hash64 = fs::read_to_string(earlier.join("claim"))?.parse()?;
        let age = fs::metadata(earlier.join(format!("{id}.material")))?.modified()?.elapsed()?;
        let released = session.with_consensus_api_v1(|api| -> Result<bool, String> {
            Ok(api.palw_derived_artifacts_v1(id).is_some_and(|(row, _, _)| original_due(horizon, age, &row.source, &row.phase))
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
    let _publish = crate::palw_retention::pin_attempt_publication(id);
    let original = crate::palw_producer::palw_retained_material_path(retention, &id);
    fs::hard_link(slot.join(format!("{id}.material")), original)?;
    fs::File::open(retention)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_relinks_only_still_required_originals() {
        let tmp = tempfile::tempdir().unwrap();
        let retention = tmp.path().join("serve");
        let held = Hash64::from_bytes([1; 64]);
        let expired = Hash64::from_bytes([2; 64]);
        for (slot, id) in [("held", held), ("earlier", expired)] {
            let path = tmp.path().join(slot);
            fs::create_dir(&path).unwrap();
            fs::write(path.join("claim"), id.to_string()).unwrap();
            fs::write(path.join(format!("{id}.material")), b"FPC1capture").unwrap();
        }
        recover_links_if(tmp.path(), &retention, |_, _| Err("busy".into())).unwrap_err();
        assert!(!retention.exists());
        recover_links_if(tmp.path(), &retention, |id, _| Ok(id == held)).unwrap();
        let path = retention.join(format!("{held}.material"));
        assert_eq!(fs::read(&path).unwrap(), b"FPC1capture");
        assert_eq!(
            path.metadata().unwrap().modified().unwrap(),
            tmp.path().join("held").join(format!("{held}.material")).metadata().unwrap().modified().unwrap()
        );
        assert!(!retention.join(format!("{expired}.material")).exists());
    }

    #[test]
    fn late_capture_waits_for_first_original_to_be_collectible() {
        let source = PalwClaimSourceV2::FreePrompt { quanta: 8, spent: Default::default() };
        let settled = PalwClaimPhaseV2::Final { final_daa: 1 };
        for horizon in [Duration::from_secs(120), Duration::from_secs(48 * 3600)] {
            assert!(!original_due(horizon, horizon - Duration::from_secs(1), &source, &settled));
            assert!(!original_due(horizon, horizon, &source, &PalwClaimPhaseV2::Provisional));
            assert!(original_due(horizon, horizon, &source, &settled));
            assert!(!original_due(horizon, horizon, &PalwClaimSourceV2::Attempt, &settled));
        }
    }
}
