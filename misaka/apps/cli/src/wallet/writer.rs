//! Local issuer protection for CLI wallets and retained service packets.
//! Signing and each outbound request are separate decisions. Observation,
//! including reconciliation of a previous send, never opens a writer.
use super::{CliError, NodeView};
use kaspa_rpc_core::{RpcError, RpcResult, RpcTransaction, RpcTransactionId, api::rpc::RpcApi};
pub(crate) use misaka_cli::writer::WriterOptions as Options;
use std::{fs::File, time::Duration};

pub(crate) fn configure(options: Options) -> Result<(), CliError> {
    misaka_cli::writer::configure(options).map_err(|e| CliError::generic(e.to_string()))
}

/// Existing offline writer, never initialize or repair a binding here.
pub(crate) fn offline(ctx: &crate::node::Ctx) -> Result<Option<File>, CliError> {
    let (params, _) = super::chain_params(ctx, ctx.network.parse().map_err(|_| CliError::generic("unknown network"))?)?;
    misaka_cli::writer::lease(&params).map_err(|e| CliError::generic(e.to_string()))
}

pub(crate) fn initialize(ctx: &crate::node::Ctx) -> crate::CliResult {
    let (params, _) = super::chain_params(ctx, ctx.network.parse().map_err(|_| CliError::generic("unknown network"))?)?;
    misaka_cli::writer::initialize(&params).map_err(|e| CliError::generic(e.to_string()))?;
    println!("{}", serde_json::json!({"writerInitialized":true,"genesis":params.genesis.hash}));
    Ok(())
}

#[must_use]
pub(crate) struct Writer<'a> {
    node: &'a NodeView,
    lease: Option<File>,
}

impl NodeView {
    pub(crate) fn writer(&self) -> Result<Writer<'_>, CliError> {
        let lease = misaka_cli::writer::lease(&self.params).map_err(|e| CliError::generic(e.to_string()))?;
        Ok(Writer { node: self, lease })
    }
}

// Keep local supervision distinct from a typed connection loss. The
// retained carrier policy may observe this result, never infer a new grant.
pub(crate) fn unresolved_submission() -> RpcError {
    RpcError::RpcSubsystem("guarded submission timed out; reconcile the original transaction".into())
}

impl Writer<'_> {
    // No new orphan or retry permission. A timeout after consuming an
    // intent is ambiguous, never a reason to recreate that intent.
    pub(crate) async fn submit(self, transaction: RpcTransaction) -> RpcResult<RpcTransactionId> {
        let request = self.node.client.submit_transaction(transaction, false);
        let result = if self.lease.is_some() {
            tokio::time::timeout(Duration::from_secs(30), request).await.map_err(|_| unresolved_submission())?
        } else {
            request.await
        };
        drop(self.lease);
        result
    }
}
