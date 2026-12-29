//! A provider reservation is a liability. Read the verified committed
//! parent without constructing a proposal, signing, or accessing a key.
use super::super::{CliResult, Ctx, Hash64, error, selected_carriage, wallet, worker_sink};
use misaka_palw_sdk::resident_job::{checked_import, court_storage_with_funding_v3, live_publication};
use serde_json::json;

#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    #[arg(long)]
    claim: Hash64,
    /// Previous page's inventory. Restart without both options if the inventory changes.
    #[arg(long, requires = "after")]
    inventory: Option<Hash64>,
    /// Previous page's nextAfter reservation ID.
    #[arg(long, requires = "inventory")]
    after: Option<Hash64>,
}

pub(crate) async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let Args { claim, inventory, after } = args;
    if claim == Hash64::default() || inventory.is_some() != after.is_some() {
        return Err(error("expected a Claim and either both resume fields or neither"));
    }
    let node = wallet::connect(ctx).await?;
    let client = &node.client;
    let params = &node.params;
    let session = client.begin_observation("gc2-court-storage").ok_or_else(|| error("Court read limit reached"))?;
    let import = checked_import(client, params).await.map_err(error)?;
    let tip = worker_sink(&node).await?;
    let cut = live_publication(client, params, tip).await.map_err(error)?;
    let (view, header) = selected_carriage(&node, tip).await?;
    if cut.import_epoch() != import || cut.selected_daa().is_some_and(|daa| daa != header.daa_score) {
        return Err(error("Court publication differs from the selected header or import"));
    }
    let original = view.state.retained_original_checked(claim).map_err(error)?;
    let page = court_storage_with_funding_v3(client, params, &cut, &view, claim, inventory.zip(after)).await.map_err(|why| {
        error(format!("Court storage history unavailable ({why}). Reacquire the selected originals and restart at the first page"))
    })?;
    if page.is_some() && original.is_none() {
        return Err(error("Court storage requires the selected Original"));
    }
    if live_publication(client, params, tip).await.map_err(error)? != cut
        || worker_sink(&node).await? != tip
        || checked_import(client, params).await.map_err(error)? != import
        || !client.same_read_session(&session)
    {
        return Err(error("Court selection or import changed during the read. Restart at the first page"));
    }
    let report = json!({
        "kind":"gc2-court-storage-v3", "readOnly":true, "signingAuthorized":false, "spendingAuthorized":false,
        "network":params.net.to_string(), "genesis":params.genesis.hash, "claim":claim,
        "selectedBlock":tip, "selectedDaa":header.daa_score.to_string(), "committedBlock":view.parent,
        "committedRoot":view.committed_root, "committedDaa":view.parent_daa.to_string(),
        "importEpoch":import.map(|n| n.to_string()), "virtualGeneration":cut.virtual_generation().map(|n| n.to_string()),
        "originalBlock":original.map(|r|r.0), "status":if page.is_some() { "observed" } else { "awaitingSelectedDocket" },
        "page":page
    });
    println!("{report}");
    Ok(())
}

#[cfg(test)]
#[test]
fn court_storage_pages_require_both_resume_fields_and_no_signing_inputs() {
    use clap::Parser;
    let h = Hash64::from_u64_word(1).to_string();
    let args = ["misaka", "palw", "gc2-court-storage", "--claim", &h];
    let accepts = |extra: &[&str]| crate::Cli::try_parse_from(args.iter().copied().chain(extra.iter().copied())).is_ok();
    assert!(accepts(&[]));
    assert!(accepts(&["--inventory", &h, "--after", &h]));
    for option in ["--inventory", "--after", "--key-file", "--approval", "--spec"] {
        assert!(!accepts(&[option, &h]));
    }
}
