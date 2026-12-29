//! Own-node operator read for one accepted request and unit. Call again
//! after every new tip or import. Never use a report as payment authority.
use kaspa_consensus_core::Hash64;
pub use kaspa_rpc_core::positive_source::{Charge, ClosureHold, Hold, Observation, Query, Receipt, Selected};
use kaspa_rpc_core::{GetPalwFenceScheduleRequest, api::rpc::RpcApi, positive_source::VIEW};
use std::io;

pub async fn selected_source_payment(client: &(impl RpcApi + ?Sized), genesis: Hash64, query: Query) -> io::Result<Observation> {
    let request = GetPalwFenceScheduleRequest { view: VIEW.into(), key: query.key()? };
    let protection = || kaspa_rpc_core::gc2_protection::selected(client, query.selected_parent, Some(genesis));
    let held = |_| io::Error::new(io::ErrorKind::WouldBlock, "selected source publication unavailable");
    let before = protection().await.map_err(held)?;
    let reply = client.get_palw_fence_schedule(request).await.map_err(|e| io::Error::other(e.to_string()))?;
    if before.is_some() && before != protection().await.map_err(held)? {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "selected source publication changed"));
    }
    Observation::decode(&reply, genesis, query)
}
