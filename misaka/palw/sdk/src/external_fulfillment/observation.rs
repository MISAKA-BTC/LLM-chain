//! Isolated P2 diagnostic. Only a local operator can supply the receiver.
//! The node sees chain coordinates, never the local receipt or directories.
//! Do not call run_journal here: an RPC reply cannot latch a journal stop,
//! record a receipt, authorize delivery, or clear an earlier safety fault.
use super::{isolated::LocalReceiver, *};
use kaspa_consensus_core::config::params::Params;
use kaspa_rpc_core::{
    api::rpc::RpcApi,
    delivery_record::{
        DeliveryScope,
        isolated::{self as chain, Check, Read},
    },
    market_position::PositionPublication,
};
use kaspa_wrpc_client::KaspaRpcClient;
use serde_json::{Value, json};
use std::os::unix::fs::MetadataExt;

fn private_dir(path: &Path) -> io::Result<(u64, u64)> {
    let m = path.symlink_metadata()?;
    if !path.is_absolute() || !m.is_dir() || m.mode() & 0o077 != 0 || m.uid() != unsafe { libc::geteuid() } {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok((m.dev(), m.ino()))
}

fn project(status: &str, ledger: Option<Read>, receipt: Option<Hash64>) -> Value {
    json!({"kind":"isolated-receiver-review-v1","readOnly":true,"resendAuthorized":false,
        "currentFulfillment":null,"status":status,"ledger":ledger.map(|l|l.coordinates()),"matchedReference":receipt})
}

fn classify(saved: Option<Hash64>, response: io::Result<Option<Receipt>>, key: Hash64) -> (&'static str, Option<Hash64>) {
    match response {
        Err(e) if matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::UnexpectedEof) => ("safety-stop", None),
        Err(_) => ("provider-unknown", None),
        Ok(None) if saved.is_none() => ("receipt-absent", None),
        Ok(Some(r)) if r.request == key && r.external_reference != Hash64::default() => match saved {
            Some(old) if old == r.external_reference => ("receipt-matched", Some(old)),
            None => ("reconcile-receipt", None),
            _ => ("safety-stop", None),
        },
        _ => ("safety-stop", None),
    }
}

async fn read(
    client: &KaspaRpcClient,
    params: &Params,
    journal: &Path,
    receiver: &Path,
    scope: DeliveryScope,
    index: u32,
    original: &Value,
    request: Request,
) -> io::Result<Value> {
    let pending = || io::Error::from(ErrorKind::WouldBlock);
    let a = private_dir(journal)?;
    let b = private_dir(receiver)?;
    let (journal, receiver) = isolated::independent_directories(journal, receiver)?;
    if a == b || private_dir(&journal)? != a || private_dir(&receiver)? != b {
        return Err(pending());
    }
    let session = client.read_session();
    let dag = client.get_block_dag_info().await.map_err(|_| pending())?;
    let tip = dag.sink;
    let Some(q) = scope.isolated_query(&original.to_string(), tip, index)? else { return Ok(project("missing-original", None, None)) };
    let before = PositionPublication::read(client, params.net, scope.genesis, tip).await.map_err(|_| pending())?;
    let daa = before.selected_daa().ok_or_else(pending)?;
    if !before.matches_params(params)
        || params.market_lock_policy_at(daa).is_none_or(|p| p.id() != scope.policy || p.network != request.network)
        || dag.network != params.net
    {
        return Err(pending());
    }
    let first = chain::observe(client, q, &before).await?;
    let saved =
        original["recordedReceipt"]["externalReference"].as_str().map(|r| r.parse::<Hash64>().map_err(|_| pending())).transpose()?;
    let (status, receipt) = match first.check {
        Check::SafetyStop => ("safety-stop", None),
        Check::Held => ("held", None),
        Check::Protected { .. } => {
            let current = recorded_delivery(&journal, scope.genesis, scope.policy, scope.source, scope.request)?;
            if &current != original || private_dir(&journal)? != a || private_dir(&receiver)? != b {
                return Err(pending());
            }
            let provider = LocalReceiver::open(&receiver, request)?;
            let reply = provider.lookup_record(scope.request);
            // Do not consume even a negative or conflicting reply until the
            // same guarded lock has been re-read after the provider response.
            if first != chain::observe(client, q, &before).await? {
                return Err(pending());
            }
            // Do not classify an absence while another receiver process
            // commits a receipt, even if the selected point did not move.
            let second = provider.lookup_record(scope.request);
            if first != chain::observe(client, q, &before).await? {
                return Err(pending());
            }
            match (reply, second) {
                (Ok(old), Ok(new)) if old == new => classify(saved, Ok(new), scope.request),
                (Err(e), _) | (_, Err(e)) => classify(saved, Err(e), scope.request),
                _ => ("provider-unknown", None),
            }
        }
    };
    let current = recorded_delivery(&journal, scope.genesis, scope.policy, scope.source, scope.request)?;
    if current["safetyStop"] == true {
        return Ok(project("safety-stop", None, None));
    }
    if &current != original || private_dir(&journal)? != a || private_dir(&receiver)? != b {
        return Err(pending());
    }
    let after = PositionPublication::read(client, params.net, scope.genesis, tip).await.map_err(|_| pending())?;
    before.check_again(&after, daa, dag.virtual_daa_score).map_err(|_| pending())?;
    if client.get_sink().await.map_err(|_| pending())?.sink != tip || !client.same_read_session(&session) {
        return Err(pending());
    }
    Ok(project(status, Some(first), receipt))
}

/// No delivery capability is accepted. The previous offline export remains
/// untouched. Keep this separate from DeliveryScope::check and portable copies.
pub async fn review_isolated_receiver(
    client: Option<&KaspaRpcClient>,
    params: &Params,
    journal: &Path,
    receiver: &Path,
    scope: DeliveryScope,
    index: u32,
) -> io::Result<Value> {
    if !params.is_paid_devnet() || scope.genesis != params.genesis.hash {
        return Err(ErrorKind::Unsupported.into());
    }
    let (mut doc, original, stop) = evidence::inspect(journal, scope.genesis, scope.policy, scope.source, Some(scope.request))?;
    let observation = match (stop, original) {
        (true, _) => project("safety-stop", None, None),
        (_, None) => project("missing-original", None, None),
        (_, Some(_)) if doc["journalEvidence"]["originalAcceptance"].is_null() => project("missing-original", None, None),
        (_, Some(r)) => match client {
            None => project("held", None, None),
            Some(client) => {
                read(client, params, journal, receiver, scope, index, &doc, r).await.unwrap_or_else(|_| project("held", None, None))
            }
        },
    };
    let current = recorded_delivery(journal, scope.genesis, scope.policy, scope.source, scope.request)?;
    // A fallback on a disconnected reader must not hide a newly persisted
    // stop or report a receipt for an earlier handoff.
    let result = if current["safetyStop"] == true || stop {
        project("safety-stop", None, None)
    } else if doc != current {
        project("held", None, None)
    } else {
        observation
    };
    if !stop && doc != current { doc = current; }
    doc["isolatedReview"] = result;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absence_requires_a_definitive_lookup_and_cannot_erase_a_receipt() {
        let h = Hash64::from_u64_word;
        let receipt = Receipt { request: h(1), external_reference: h(2) };
        assert_eq!(classify(Some(h(2)), Ok(Some(receipt)), h(1)), ("receipt-matched", Some(h(2))));
        assert_eq!(classify(None, Ok(None), h(1)).0, "receipt-absent");
        assert_eq!(classify(None, Ok(Some(receipt)), h(1)).0, "reconcile-receipt");
        assert_eq!(classify(Some(h(2)), Err(ErrorKind::TimedOut.into()), h(1)).0, "provider-unknown");
        assert_eq!(classify(Some(h(2)), Ok(None), h(1)).0, "safety-stop");
        assert_eq!(classify(Some(h(3)), Ok(Some(receipt)), h(1)).0, "safety-stop");
        assert_eq!(classify(None, Ok(Some(receipt)), h(3)).0, "safety-stop");
    }
}
