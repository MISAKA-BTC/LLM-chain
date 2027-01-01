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
    session: kaspa_wrpc_client::client::ReadSession,
}

impl NodeView {
    pub(crate) fn writer(&self) -> Result<Writer<'_>, CliError> {
        let lease = misaka_cli::writer::lease(&self.params).map_err(|e| CliError::generic(e.to_string()))?;
        Ok(Writer { node: self, lease, session: self.client.read_session() })
    }
}

// Keep local supervision distinct from a typed connection loss. The
// retained carrier policy may observe this result, never infer a new grant.
pub(crate) fn unresolved_submission() -> RpcError {
    RpcError::RpcSubsystem("guarded submission unconfirmed, reconcile the original transaction".into())
}

// Persisting the intent can span a stop. Keep the old marker locked until
// the installed writer has revalidated the same chain for the actual RPC.
fn refresh<P>(held: Option<P>, acquire: impl FnOnce() -> std::io::Result<Option<P>>) -> RpcResult<Option<P>> {
    let fresh = acquire().map_err(|e| RpcError::RpcSubsystem(format!("local submission withheld: {e}")))?;
    if fresh.is_some() != held.is_some() {
        return Err(RpcError::RpcSubsystem("issuer binding changed before send; reconcile the original intent".into()));
    }
    drop(held);
    Ok(fresh)
}

// Never keep an old marker through an asynchronous wait. A stop during
// the final poll also invalidates the reply, even an apparent acceptance.
async fn send_guarded<P, T>(
    original: P,
    mut acquire: impl FnMut() -> std::io::Result<Option<P>>,
    request: impl std::future::Future<Output = RpcResult<T>>,
) -> RpcResult<T> {
    use std::task::Poll;
    let mut first = Some(original);
    let mut request = std::pin::pin!(request);
    std::future::poll_fn(|cx| {
        let lease = if let Some(held) = first.take() {
            refresh(Some(held), &mut acquire)?
        } else {
            match acquire() {
                Ok(Some(fresh)) => Some(fresh),
                _ => return Poll::Ready(Err(unresolved_submission())),
            }
        };
        let result = request.as_mut().poll(cx);
        drop(lease);
        if result.is_ready() && !matches!(acquire(), Ok(Some(_))) {
            return Poll::Ready(Err(unresolved_submission()));
        }
        result
    })
    .await
}

impl Writer<'_> {
    // No new orphan or retry permission. A timeout after consuming an
    // intent is ambiguous, never a reason to recreate that intent.
    pub(crate) async fn submit(self, transaction: RpcTransaction) -> RpcResult<RpcTransactionId> {
        let renew = || {
            let lease = misaka_cli::writer::lease(&self.node.params)?;
            if lease.is_some() && !self.node.client.same_read_session(&self.session) {
                return Err(std::io::Error::other("protected submission connection changed"));
            }
            Ok(lease)
        };
        let Some(lease) = self.lease else {
            drop(refresh(None, renew)?);
            return self.node.client.submit_transaction(transaction, false).await;
        };
        let request = self.node.client.submit_transaction(transaction, false);
        tokio::time::timeout(Duration::from_secs(30), send_guarded(lease, renew, request))
            .await
            .map_err(|_| unresolved_submission())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_rechecks_after_persisting_intent_and_cannot_downgrade_a_held_writer() {
        use std::rc::Rc;
        let locked = Rc::new(());
        let fresh = refresh(Some(locked.clone()), || {
            assert_eq!(Rc::strong_count(&locked), 2);
            Ok(Some(locked.clone()))
        })
        .unwrap();
        assert_eq!(Rc::strong_count(&locked), 2);
        drop(fresh);
        assert_eq!(Rc::strong_count(&locked), 1);
        assert!(refresh::<()>(None, || Ok(None)).unwrap().is_none());
        assert!(refresh(None, || Ok(Some(()))).is_err());
        assert!(refresh(Some(()), || Ok(None)).is_err());
        let refused = refresh(Some(()), || Err(std::io::Error::other("stop during intent sync"))).unwrap_err();
        assert!(matches!(refused, RpcError::RpcSubsystem(_)));
        assert!(!kaspa_wrpc_client::error::rpc_error_is_transient_transport(&refused));
    }

    #[test]
    fn a_pending_wallet_send_cannot_reuse_a_lease_or_accept_a_reply_after_withdrawal() {
        use std::{
            future::{Future, poll_fn},
            task::{Context, Poll, Waker},
        };
        let mut cx = Context::from_waker(Waker::noop());
        let mut calls = 0;
        {
            let request = poll_fn(|_| {
                calls += 1;
                Poll::<RpcResult<u8>>::Pending
            });
            let mut grant = Some(());
            let mut send = std::pin::pin!(send_guarded((), || Ok(grant.take()), request));
            assert!(send.as_mut().poll(&mut cx).is_pending());
            assert!(matches!(send.as_mut().poll(&mut cx), Poll::Ready(Err(RpcError::RpcSubsystem(_)))));
        }
        assert_eq!(calls, 1);
        let mut grant = Some(());
        let stopped = send_guarded((), || Ok(grant.take()), async { Ok(7) });
        let Poll::Ready(Err(error)) = std::pin::pin!(stopped).as_mut().poll(&mut cx) else { panic!("stale response") };
        assert_eq!(error.to_string(), unresolved_submission().to_string());
        assert!(!kaspa_wrpc_client::error::rpc_error_is_transient_transport(&error));
        let live = send_guarded((), || Ok(Some(())), async { Ok(7) });
        assert!(matches!(std::pin::pin!(live).as_mut().poll(&mut cx), Poll::Ready(Ok(7))));
        let held = send_guarded::<_, u8>((), || Ok(None), async { panic!("entered transport without a grant") });
        assert!(matches!(std::pin::pin!(held).as_mut().poll(&mut cx), Poll::Ready(Err(_))));
    }
}
