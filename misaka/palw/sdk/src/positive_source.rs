//! Own-node operator read for one accepted request and unit. Call again
//! after every new tip or import. Never use a report as payment authority.
use kaspa_consensus_core::Hash64;
pub use kaspa_rpc_core::positive_source::{Charge, ClosureHold, Hold, Observation, Query, Receipt, Selected};
use kaspa_rpc_core::{
    GetPalwFenceScheduleRequest,
    api::rpc::RpcApi,
    positive_source::{ACCOUNTING_VIEW, VIEW},
};
use std::io;

pub async fn selected_source_payment(client: &(impl RpcApi + ?Sized), genesis: Hash64, query: Query) -> io::Result<Observation> {
    read(client, genesis, query, false).await
}

/// Require the exact Case funding breakdown. Do not silently accept a reply
/// from the older amount-only view when the operator requests repricing.
pub async fn selected_source_accounting(client: &(impl RpcApi + ?Sized), genesis: Hash64, query: Query) -> io::Result<Observation> {
    read(client, genesis, query, true).await
}

async fn read(client: &(impl RpcApi + ?Sized), genesis: Hash64, query: Query, accounting: bool) -> io::Result<Observation> {
    let view = if accounting { ACCOUNTING_VIEW } else { VIEW };
    let request = GetPalwFenceScheduleRequest { view: view.into(), key: query.key()? };
    let protection = || kaspa_rpc_core::gc2_protection::selected(client, query.selected_parent, Some(genesis));
    let held = |_| io::Error::new(io::ErrorKind::WouldBlock, "selected source publication unavailable");
    let before = protection().await.map_err(held)?;
    let reply = client.get_palw_fence_schedule(request).await.map_err(|e| io::Error::other(e.to_string()))?;
    if before != protection().await.map_err(held)? {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "selected source publication changed"));
    }
    Observation::decode_view(&reply, genesis, query, accounting)
}

mod candidate;
pub use candidate::{PaymentCandidate, selected_source_candidate};
