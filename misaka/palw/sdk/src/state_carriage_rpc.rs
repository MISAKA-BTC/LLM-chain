//! Bounded live carriage capture against a caller-pinned header and local ruleset.
use kaspa_consensus_core::{Hash64, config::params::Params, palw_state_carriage_rpc_v1::*};
use kaspa_rpc_core::api::rpc::RpcApi;
pub use kaspa_rpc_core::pq_account::isolated_owner;
use kaspa_wrpc_client::KaspaRpcClient;

pub mod public_keys;

/// Read both generations at the header-committed parent. The retained
/// registration can be stale even when the account is still present.
/// The selected post-state must be obtained independently at the chosen cut.
pub fn committed_falcon_credentials(
    view: &PalwStateCarriageVerifiedV1, owner: Hash64, schedule: kaspa_consensus_core::pq_accounts::FalconSchedule,
) -> std::io::Result<kaspa_rpc_core::pq_account::credentials::Credentials> {
    let registry = view.state.kernel_route().ok_or(std::io::ErrorKind::WouldBlock)?;
    if !view.state.last_point().is_some_and(|p| (p.block,p.daa_score)==(view.parent,view.parent_daa))
        || view.state.state_root() != view.state_root || owner == Hash64::default() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    kaspa_rpc_core::pq_account::credentials::Credentials::read(registry,owner,schedule)
}

/// Retry a read at the same RPC arguments. Callers revalidate the selected
/// header after assembling the response. Never use this for submissions.
pub async fn read_with_transport_retry<T, F>(
    mut read: impl FnMut() -> F,
) -> Result<T, kaspa_rpc_core::error::RpcError>
where
    F: std::future::Future<Output = Result<T, kaspa_rpc_core::error::RpcError>>,
{
    let mut delays = [250, 500, 1000].into_iter();
    loop {
        match read().await {
            Err(e) if kaspa_wrpc_client::error::rpc_error_is_transient_transport(&e) => {
                    let Some(ms) = delays.next() else { return Err(e) };
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                }
            result => return result,
        }
    }
}

/// Public read family on the existing getPalwFenceSchedule method.
pub enum Gc2FenceView<'a> {
    Quote { version: u16, origin: Hash64, acceptance_daa: u64, schedule_packet: &'a [u8] },
    Status { reservation: Hash64, candidate_blue: u64, candidate_daa: u64 },
    Original { registration_slot: Hash64 },
    G14 { claim: Hash64 },
    Funding { reservation: Hash64 },
}

/// Each read pins one selected tip. Preserve unavailable and not-found responses, including
/// the node's quote rejection reason, so signers can distinguish waiting from a closed contract.
pub async fn gc2_fence_view(client: &KaspaRpcClient, tip: Hash64, view: Gc2FenceView<'_>)
    -> Result<kaspa_rpc_core::GetPalwFenceScheduleResponse, kaspa_rpc_core::error::RpcError> {
    use kaspa_rpc_core::{GetPalwFenceScheduleRequest, error::RpcError};
    let (view, key, max_reply) = match view {
        Gc2FenceView::Quote { version, origin, acceptance_daa, schedule_packet } => {
            use std::fmt::Write;
            let view = match version {
                4 => "gc2-selected-calendar-v4",
                6 => "gc2-selected-calendar-v6",
                _ => return Err(RpcError::General("unsupported GC2 quote version".into())),
            };
            if schedule_packet.is_empty() || schedule_packet.len() > 24 * 1024 {
                return Err(RpcError::General("GC2 quote packet exceeds its wire bound".into()));
            }
            let mut key = format!("{tip}/{origin}/{acceptance_daa}/");
            key.reserve(2 * schedule_packet.len());
            for byte in schedule_packet { write!(key, "{byte:02x}").expect("writing to String"); }
            (view, key, 64 << 10)
        }
        Gc2FenceView::Status { reservation, candidate_blue, candidate_daa } =>
            ("gc2-conditional-status-v6", format!("{tip}/{reservation}/{candidate_blue}/{candidate_daa}"), 32 << 10),
        Gc2FenceView::Original { registration_slot } => ("gc2-claim-service-v6", format!("{tip}/original/{registration_slot}"), 2048),
        Gc2FenceView::G14 { claim } => ("gc2-claim-service-v6", format!("{tip}/g14/{claim}"), 2048),
        Gc2FenceView::Funding { reservation } => ("gc2-selected-funding-v6", format!("{tip}/{reservation}/current"), 2048),
    };
    let session = client.read_session();
    let protection = kaspa_rpc_core::gc2_protection::selected(client, tip, None).await?;
    let response = read_with_transport_retry(|| client.get_palw_fence_schedule(GetPalwFenceScheduleRequest {
        view: view.into(), key: key.clone(),
    })).await?;
    if response.view_json.len() > max_reply { return Err(RpcError::General("GC2 view exceeds its bounded response".into())); }
    if (protection.is_some() && kaspa_rpc_core::gc2_protection::selected(client, tip, None).await? != protection)
        || !client.same_read_session(&session) {
        return Err(RpcError::ConsensusInTransitionalIbdState);
    }
    Ok(response)
}

pub async fn fetch_state_carriage_v1(
    client: &KaspaRpcClient,
    params: &Params,
    pinned: Hash64,
) -> Result<PalwStateCarriageVerifiedV1, String> {
    fetch_pinned_carriage(client, params, pinned).await
}

pub(crate) async fn fetch_pinned_carriage(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    pinned: Hash64,
) -> Result<PalwStateCarriageVerifiedV1, String> {
    let identity = |s: String| s;
    let limit = PALW_CARRIAGE_RPC_MAX_PAGE_BYTES_V1;
    let mut assembler: Option<PalwStateCarriageAssemblerV1> = None;
    loop {
        let offset = assembler.as_ref().map_or(0, |a| a.cursor());
        let response = read_with_transport_retry(|| client.get_palw_state_carriage(kaspa_rpc_core::GetPalwStateCarriageRequest {
                block_hash: pinned.to_string(),
                offset,
                limit_bytes: limit as u32,
            }))
            .await
            .map_err(|e| format!("getPalwStateCarriage: {e}"))?;
        if !response.available {
            return Err(format!("the node serves no carriage for {pinned}: {}", response.reason));
        }
        let header = |h: Option<&kaspa_rpc_core::RpcHeader>, name: &str| {
            kaspa_consensus_core::header::Header::try_from(h.ok_or_else(|| identity(format!("the page omits the {name}")))?)
                .map_err(|e| identity(format!("{name}: {e}")))
        };
        let page = PalwStateCarriagePageV1 {
            header: header(response.header.as_ref(), "header")?,
            parent_header: header(response.parent_header.as_ref(), "parent header")?,
            fork_choice: if response.fork_choice_opening.is_empty() {
                None
            } else {
                Some(borsh::from_slice(&response.fork_choice_opening).map_err(|e| identity(format!("fork-choice opening: {e}")))?)
            },
            state_root: response.state_root.parse::<Hash64>().map_err(|e| identity(format!("served state root: {e}")))?,
            total_bytes: response.total_bytes,
            offset: response.offset,
            bytes: response.bytes,
        };
        // Exact page lengths: a node that trickles one byte per page cannot stretch the bounded download.
        let expected_len = (page.total_bytes.saturating_sub(offset)).min(limit as u64);
        if page.bytes.len() as u64 != expected_len {
            return Err(identity(format!("a page carries {} bytes where {expected_len} are due", page.bytes.len())));
        }
        if assembler.is_none() {
            assembler =
                Some(PalwStateCarriageAssemblerV1::new(pinned, &page, PALW_CARRIAGE_RPC_MAX_TOTAL_BYTES_V1).map_err(identity)?);
        }
        let a = assembler.as_mut().ok_or_else(|| identity("the carriage assembler is missing".into()))?;
        a.push(&page).map_err(identity)?;
        if a.is_complete() {
            break;
        }
    }
    assembler.ok_or_else(|| identity("no page was assembled".into()))?.finish(params).map_err(identity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_rpc_core::error::RpcError;

    #[test]
    fn read_recovers_from_lost_reply_but_preserves_node_refusal() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        let run = |mut replies: std::vec::IntoIter<Result<u8, RpcError>>| {
            let value = runtime.block_on(read_with_transport_retry(|| std::future::ready(replies.next().unwrap())));
            (value, replies.len())
        };
        let (result, left) = run(vec![Err(RpcError::ClientRequestTimeout), Ok(3)].into_iter());
        assert_eq!((result.unwrap(), left), (3, 0));
        let (result, left) = run(vec![Err(RpcError::RpcSubsystem("RPC request timed out".into())), Ok(3)].into_iter());
        assert!(result.is_err());
        assert_eq!(left, 1);
        let (result, left) = run(vec![Err(RpcError::ClientRequestTimeout); 5].into_iter());
        assert!(matches!(result, Err(RpcError::ClientRequestTimeout)));
        assert_eq!(left, 1);
    }
}
