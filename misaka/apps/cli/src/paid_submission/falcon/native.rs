//! Isolated native management shares the dual-signed packet and funding path.
//! Native account operations and read-only observations only.
use super::{CliResult, Ctx, Hash64, RpcApi, account, error, selected_carriage, wallet};
use crate::paid_submission::check_paid_profile;
use kaspa_consensus_core::pq_accounts::wallet::Reader;
use serde_json::json;

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Check a committed parent against the selected account without reading keys.
    Status {
        #[arg(long)]
        owner: Hash64,
    },
    /// Review a detached emergency packet or local public backup against the authenticated parent. Never sends.
    ReviewEmergency(account::Emergency),
    /// Inspect the original invocation without a signing key or submission authority.
    Receipt(super::outbox::Receipt),
    /// Fund an already dual-signed native account registration or rotation.
    Account(account::Packet),
}

impl Command {
    pub async fn run(self, ctx: &Ctx) -> CliResult {
        let launch = ctx
            .paid_devnet
            .as_deref()
            .filter(|_| ctx.network == "devnet-1" && ctx.rpc.as_deref().is_some_and(crate::node::paid_devnet_rpc_is_loopback))
            .and_then(|params| Reader::Native.launch(params))
            .ok_or_else(|| error("expected isolated native PQ trial"))?;
        let node = wallet::connect(ctx).await?;
        if Reader::Native.launch(&node.params) != Some(launch) {
            return Err(error("native account profile changed during connection"));
        }
        let window = account::Window::start(&node).await?;
        check_paid_profile(&node).await?;
        let pinned = node.client.get_sink().await.map_err(error)?.sink;
        let (view, head) = selected_carriage(&node, pinned).await?;
        let owner = match &self {
            Self::Status { owner } => *owner,
            Self::Account(packet) => packet.owner,
            Self::Receipt(receipt) => receipt.owner,
            Self::ReviewEmergency(packet) => packet.owner,
        };
        let review = account::Review { window: &window, node: &node, view: &view, pinned, daa: head.daa_score, launch, owner };
        if let Self::ReviewEmergency(packet) = &self {
            return packet.inspect(&review).await;
        }
        if let Self::Receipt(receipt) = &self {
            return receipt.observe(&review, ctx).await;
        }
        if let Self::Account(packet) = self {
            return packet.execute(&review).await;
        }
        let (snapshot, authorization) = if head.daa_score < launch.activation_daa {
            review.stable().await?;
            (None, json!(null))
        } else {
            let (snapshot, authorization) = review.owner_status().await?;
            (Some(snapshot), authorization)
        };
        println!(
            "{}",
            json!({
                "genesis": node.params.genesis.hash, "paramsId": node.params.consensus_params_id(),
                "scheduleId": node.params.consensus_schedule_id(), "activationDaa": launch.activation_daa,
                "committedBy": pinned, "selectedParent": view.parent, "parentDaa": view.parent_daa,
                "root": view.state_root, "committedRoot": view.committed_root, "selectedPostState": snapshot,
                "enrollmentVacant": authorization["registrationVacant"], "authorization":authorization, "evmPq": false,
            })
        );
        Ok(())
    }
}
