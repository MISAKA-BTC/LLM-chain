//! Offline backups carry a locally pinned inventory. GC additionally consults an
//! operator node for a positive finalized release. Normal mining never deletes.
use crate::{CliError, CliResult, node::Ctx};
use kaspa_consensus_core::Hash64;
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::managed_archive::{Archive, ArchivePaths, ReleaseProof};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(clap::Args, Debug)]
pub struct Args {
    #[arg(value_enum)]
    action: Action,
    #[arg(long)]
    claim: Hash64,
    /// Chain genesis whose original journal is being managed.
    #[arg(long)]
    genesis: Hash64,
    /// Operator-owned directory containing the original or Panel journal.
    #[arg(long)]
    directory: PathBuf,
    /// Separate operator-owned backup directory (may be a mounted archive).
    #[arg(long)]
    backup: PathBuf,
    /// Pinned BLAKE2b-512 from save. Required to restore after loss of the original inventory.
    #[arg(long)]
    inventory_digest: Option<String>,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum Action {
    Save,
    Restore,
    Gc,
    /// Remove all pinned hot/cold copies with a finalized fast release.
    GcManaged,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyRelease {
    kind: String,
    version: u32,
    claim_id: Hash64,
    genesis: Hash64,
    release: bool,
    finalized_anchor: Hash64,
    original_block: Hash64,
    award_block: Hash64,
}

fn legacy_pair(json: &str, claim: Hash64, genesis: Hash64) -> std::io::Result<(Hash64, Hash64)> {
    let view: LegacyRelease = serde_json::from_str(json)?;
    if view.version != 1
        || view.kind != "palwCourtArchiveRelease"
        || view.genesis != genesis
        || view.claim_id != claim
        || !view.release
        || [view.finalized_anchor, view.original_block, view.award_block].contains(&Hash64::default())
    {
        return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "finalized legacy archive release unavailable"));
    }
    Ok((view.original_block, view.award_block))
}

pub async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let claim = args.claim;
    let genesis = args.genesis;
    let archive = Archive::open(&ArchivePaths { genesis, claim, directory: args.directory, backup: args.backup })
        .map_err(|e| CliError::generic(e.to_string()))?;
    let action = args.action;
    let reader = if matches!(action, Action::Gc | Action::GcManaged) {
        Some(std::sync::Arc::new(crate::palw_derived::connect(ctx).await?))
    } else {
        None
    };
    let expected = args.inventory_digest;
    let live = reader.clone();
    let runtime = tokio::runtime::Handle::current();
    let timeout = std::time::Duration::from_secs(ctx.timeout_secs.max(1));
    let result = tokio::task::spawn_blocking(move || {
        let read = || -> std::io::Result<String> {
            let node = live.as_ref().ok_or_else(|| std::io::Error::other("archive GC needs an operator node"))?;
            let query = kaspa_rpc_core::GetPalwCourtStateRequest {
                claim_hex: claim.to_string(),
                batch_open: "archive-release".into(),
                ..Default::default()
            };
            let r = runtime
                .block_on(async { tokio::time::timeout(timeout, node.client.get_palw_court_state(query)).await })
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))?
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            if !r.available || !r.found {
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "missing selected Court release"));
            }
            Ok(r.view_json)
        };
        match action {
            Action::Save => archive.save().map(|digest| (Some(digest), None)),
            Action::Restore => archive.restore(expected.as_deref()).map(|_| (None, None)),
            Action::Gc => {
                let expected = legacy_pair(&read()?, claim, genesis)?;
                archive
                    .gc_legacy(|| {
                        if legacy_pair(&read()?, claim, genesis)? != expected {
                            return Err(std::io::Error::other("legacy Court release changed"));
                        }
                        Ok(())
                    })
                    .map(|_| (None, None))
            }
            Action::GcManaged => archive
                .collect_with_release(None, || Ok(serde_json::from_str::<ReleaseProof>(&read()?)?))
                .map(|receipt| (None, Some(receipt))),
        }
    })
    .await;
    if let Some(node) = reader {
        let _ = node.client.disconnect().await;
    }
    let (saved_digest, managed_gc) =
        result.map_err(|e| CliError::generic(e.to_string()))?.map_err(|e| CliError::generic(e.to_string()))?;
    println!(
        "{}",
        serde_json::json!({"claim":args.claim,"genesis":args.genesis,"operation":format!("{action:?}"),"inventoryDigest":saved_digest,"managedGc":managed_gc})
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn legacy_archive_release_retains_exact_original_and_award_when_finality_advances() {
    let h = Hash64::from_u64_word;
    let mut view = serde_json::json!({"kind":"palwCourtArchiveRelease","version":1,"genesis":h(1),
        "claimId":h(2),"release":true,"finalizedAnchor":h(3),"originalBlock":h(4),"awardBlock":h(5)});
    let read = |v: &serde_json::Value| legacy_pair(&v.to_string(), h(2), h(1));
    let pair = read(&view).unwrap();
    view["finalizedAnchor"] = serde_json::json!(h(6));
    assert_eq!(read(&view).unwrap(), pair);
    view["awardBlock"] = serde_json::json!(h(7));
    assert_ne!(read(&view).unwrap(), pair);
    view["release"] = false.into();
    assert!(read(&view).is_err());
}
