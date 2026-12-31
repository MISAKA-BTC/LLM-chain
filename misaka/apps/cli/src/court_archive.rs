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

pub async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let archive = Archive::open(&ArchivePaths {
        genesis: args.genesis,
        claim: args.claim,
        directory: args.directory.clone(),
        backup: args.backup.clone(),
    })
    .map_err(|e| CliError::generic(e.to_string()))?;
    let action = args.action;
    let mut managed_proof = None;
    if matches!(action, Action::Gc | Action::GcManaged) {
        let reader = crate::palw_derived::connect(ctx).await?;
        let query = kaspa_rpc_core::GetPalwCourtStateRequest {
            claim_hex: args.claim.to_string(),
            batch_open: "archive-release".into(),
            ..Default::default()
        };
        let reply = reader.client.get_palw_court_state(query).await;
        let _ = reader.client.disconnect().await;
        let r = reply.map_err(|e| CliError::connection(e.to_string()))?;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Release {
            kind: String,
            version: u32,
            claim_id: Hash64,
            genesis: Hash64,
            release: bool,
            finalized_anchor: Hash64,
            original_block: Option<Hash64>,
            award_block: Option<Hash64>,
        }
        if matches!(action, Action::GcManaged) {
            let proof: ReleaseProof =
                serde_json::from_str(&r.view_json).map_err(|_| CliError::generic("missing finalized fast release proof"))?;
            if !r.available || !r.found {
                return Err(CliError::generic("missing selected fast release"));
            }
            proof.validate(args.claim, args.genesis).map_err(|e| CliError::generic(e.to_string()))?;
            managed_proof = Some(proof);
        } else {
            let view: Release =
                serde_json::from_str(&r.view_json).map_err(|_| CliError::generic("missing authenticated release response"))?;
            if !r.available
                || !r.found
                || view.version != 1
                || view.kind != "palwCourtArchiveRelease"
                || view.genesis != args.genesis
                || view.claim_id != args.claim
                || !view.release
                || view.finalized_anchor == Hash64::default()
                || view.original_block.is_none()
                || view.award_block.is_none()
            {
                return Err(CliError::generic("finalized and current state do not both confirm archive release"));
            }
        }
    }
    let expected = args.inventory_digest;
    let (saved_digest, managed_gc) = tokio::task::spawn_blocking(move || match action {
        Action::Save => archive.save().map(|digest| (Some(digest), None)),
        Action::Restore => archive.restore(expected.as_deref()).map(|_| (None, None)),
        Action::Gc => archive.gc_legacy().map(|_| (None, None)),
        Action::GcManaged => archive
            .collect_verified(managed_proof.ok_or_else(|| std::io::Error::other("missing finalized managed GC proof"))?)
            .map(|receipt| (None, Some(receipt))),
    })
    .await
    .map_err(|e| CliError::generic(e.to_string()))?
    .map_err(|e| CliError::generic(e.to_string()))?;
    println!(
        "{}",
        serde_json::json!({"claim":args.claim,"genesis":args.genesis,"operation":format!("{action:?}"),"inventoryDigest":saved_digest,"managedGc":managed_gc})
    );
    Ok(())
}
