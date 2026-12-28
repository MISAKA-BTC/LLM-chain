use std::{cmp::max, sync::Arc};

use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1};
use kaspa_consensus_core::BlockHash; // PR-9.5e: block hashes are Hash64
use kaspa_consensus_core::api::{ChainAncestorSliceV1, ChainHistoryScopeV1, ConsensusApi};
use kaspa_p2p_lib::{
    IncomingRoute, Router,
    common::{DEFAULT_TIMEOUT, ProtocolError},
    convert::header::HeaderFormat,
    dequeue, dequeue_with_request_id, make_response,
    pb::{self, BlockHeadersMessage, DoneHeadersMessage, kaspad_message::Payload},
};
use log::debug;

use crate::{flow_context::FlowContext, flow_trait::Flow};

// Return true only for enqueued frames: the peer owes exactly one
// RequestNextHeaders for each of those, including the last frame.
fn advance_header_page(
    page: &mut std::ops::Range<usize>,
    total: usize,
    sent: Result<(), ProtocolError>,
) -> Result<bool, ProtocolError> {
    match sent {
        Ok(()) => {
            let count = page.len();
            page.start = page.end;
            page.end = total.min(page.start.saturating_add(count));
            Ok(true)
        }
        // Router rejects this before try_send. The rejected protobuf is
        // gone, so rebuild only a prefix from the same ordered hashes.
        Err(ProtocolError::LocalTransportCapacityUnavailable(_)) if page.len() > 1 => {
            page.end = page.start + page.len() / 2;
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Each callback owns exactly one consensus session. Only a complete verdict
/// retains it for the first header page. DEFAULT_TIMEOUT is the receiver's
/// existing response window, shared by all slices of this ancestry request.
async fn authenticate_header_range<S, F, Fut>(
    mut read: F, closed: impl Fn() -> bool,
) -> Result<(S, bool), ProtocolError>
where
    F: FnMut(Option<ChainHistoryScopeV1>) -> Fut,
    Fut: std::future::Future<Output = Result<(S, ChainAncestorSliceV1), ProtocolError>>,
{
    let check = async {
        let mut scope = None;
        let mut progress = 0;
        loop {
            if closed() { return Err(ProtocolError::ConnectionClosed); }
            let (session, step) = read(scope).await?;
            if closed() { return Err(ProtocolError::ConnectionClosed); }
            match step {
                ChainAncestorSliceV1::Complete(is_ancestor) => return Ok((session, is_ancestor)),
                ChainAncestorSliceV1::LocalUnavailable(reason) => return Err(ProtocolError::LocalNativeResourceUnavailable(reason)),
                ChainAncestorSliceV1::Continue { scope: next_scope, authenticated_edges } => {
                    if scope.is_some_and(|prior| prior != next_scope) || authenticated_edges <= progress {
                        return Err(ProtocolError::LocalNativeResourceUnavailable("authenticated ancestry stopped advancing".into()));
                    }
                    scope = Some(next_scope);
                    progress = authenticated_edges;
                }
            }
            drop(session);
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(DEFAULT_TIMEOUT, check).await
        .map_err(|_| ProtocolError::LocalNativeResourceUnavailable("header ancestry response deadline elapsed".into()))?
}

pub struct RequestHeadersFlow {
    ctx: FlowContext,
    router: Arc<Router>,
    incoming_route: IncomingRoute,
    header_format: HeaderFormat,
}

#[async_trait::async_trait]
impl Flow for RequestHeadersFlow {
    fn router(&self) -> Option<Arc<Router>> {
        Some(self.router.clone())
    }

    async fn start(&mut self) -> Result<(), ProtocolError> {
        self.start_impl().await
    }
}

// Each frame can outlive its session while waiting for the next request.
// The requested endpoints are immutable, so a longer tip is fine. Crossing
// a DB, import epoch, pruning point or retention boundary requires a new read.
type HeaderScope = Option<(ChainHistoryScopeV1, BlockHash)>;

fn header_scope(api: &dyn ConsensusApi) -> Result<HeaderScope, ProtocolError> {
    Ok(api.virtual_chain_stamp_v1()?.map(|stamp| (stamp.history, stamp.retention_root)))
}

fn check_header_scope(current: bool, expected: HeaderScope, observed: HeaderScope) -> Result<(), ProtocolError> {
    if current && expected == observed {
        Ok(())
    } else {
        Err(ConsensusError::History(HistoryReadV1::GenerationChanged, "header serving context changed".into()).into())
    }
}

impl RequestHeadersFlow {
    pub fn new(ctx: FlowContext, router: Arc<Router>, incoming_route: IncomingRoute, header_format: HeaderFormat) -> Self {
        Self { ctx, router, incoming_route, header_format }
    }

    async fn start_impl(&mut self) -> Result<(), ProtocolError> {
        const MAX_BLOCKS: usize = 1 << 10;
        // Internal consensus logic requires that `max_blocks > mergeset_size_limit`
        let max_blocks = max(MAX_BLOCKS, self.ctx.config.mergeset_size_limit_history().upper_bound() as usize + 1);
        let header_format = self.header_format;

        loop {
            let (msg, request_id) = dequeue_with_request_id!(self.incoming_route, Payload::RequestHeaders)?;
            let (high, mut low) = msg.try_into()?;

            let consensus = self.ctx.consensus();
            let (mut session, is_ancestor) = authenticate_header_range(
                |scope| {
                    let consensus = &consensus;
                    async move {
                        let session = consensus.session().await;
                        let step = session.clone().spawn_blocking(move |c| c.chain_ancestor_slice_v1(low, high, scope)).await?;
                        Ok((session, step))
                    }
                },
                || self.incoming_route.is_closed(),
            ).await?;
            let owner = session.weak_consensus_api_v1();
            let current = || owner.ptr_eq(&self.ctx.consensus().unguarded_session().weak_consensus_api_v1());
            let original = session.clone().spawn_blocking(|api| header_scope(api)).await?;
            check_header_scope(current(), original, original)?;
            if !is_ancestor {
                return Err(ProtocolError::OtherOwned(format!(
                    "get_hashes_between's low hash {} is not a chain ancestor of {}", low, high
                )));
            }
            debug!("Received RequestHeaders: high {}, low {}", high, low);

            // max_blocks MUST be > merge_set_size_limit
            while low != high {
                debug!("Getting block headers between {} and {}", high, low);

                let hashes = Arc::new(session.clone().spawn_blocking(move |c| {
                    c.get_hashes_between(low, high, max_blocks).map(|(hashes, _)| hashes)
                }).await?);
                let last = *hashes.last().filter(|&&id| id != low).ok_or_else(||
                    ConsensusError::History(HistoryReadV1::Unavailable, "header page made no progress".into()))?;
                debug!("Got {} header hashes above {}", hashes.len(), low);

                let mut page = 0..hashes.len();
                while !page.is_empty() {
                    let range = page.clone();
                    let page_hashes = Arc::clone(&hashes);
                    let block_headers = session.clone().spawn_blocking(move |c| {
                        Self::read_header_page(c, &page_hashes[range], header_format)
                    }).await?;
                    check_header_scope(current(), original, original)?;
                    let response = make_response!(Payload::BlockHeaders, BlockHeadersMessage { block_headers }, request_id);
                    if !advance_header_page(&mut page, hashes.len(), self.router.enqueue(response).await)? {
                        debug!("Retrying unsent headers above {low} at offset {} with {} headers", page.start, page.len());
                        continue;
                    }

                    drop(session);
                    dequeue!(self.incoming_route, Payload::RequestNextHeaders)?;
                    session = consensus.session().await;
                    let observed = session.clone().spawn_blocking(|api| header_scope(api)).await?;
                    check_header_scope(current(), original, observed)?;
                }
                low = last;
            }

            drop(session);
            self.router.enqueue(make_response!(Payload::DoneHeaders, DoneHeadersMessage {}, request_id)).await?;
        }
    }

    fn read_header_page(
        consensus: &dyn ConsensusApi,
        hashes: &[BlockHash],
        header_format: HeaderFormat,
    ) -> Result<Vec<pb::BlockHeader>, ProtocolError> {
        let mut block_headers = Vec::with_capacity(hashes.len());
        for &hash in hashes {
            block_headers.push(<pb::BlockHeader>::from((header_format, &*consensus.get_header(hash)?)));
        }
        Ok(block_headers)
    }
}

#[cfg(test)]
mod ancestry_tests {
    use super::*;
    use std::{cell::Cell, future::ready};

    #[test]
    fn only_unqueued_capacity_refusal_splits_a_nonempty_page() {
        let capacity = || ProtocolError::LocalTransportCapacityUnavailable("test budget".into());
        let mut page = 0..5;
        let mut delivered = Vec::new();
        let mut acknowledgements = 0;
        for (expected, result) in [(0..5, Err(capacity())), (0..2, Ok(())), (2..4, Err(capacity())), (2..3, Ok(())),
                                   (3..4, Ok(())), (4..5, Ok(()))] {
            assert_eq!(page, expected);
            if advance_header_page(&mut page, 5, result).unwrap() {
                delivered.extend(expected);
                acknowledgements += 1;
            }
        }
        assert_eq!(page, 5..5);
        assert_eq!(delivered, vec![0, 1, 2, 3, 4]);
        assert_eq!(acknowledgements, 4);
        for (mut page, error) in [(4..5, capacity()), (1..5, ProtocolError::ConnectionClosed),
                                  (1..5, ProtocolError::OutgoingRouteCapacityReached("test peer".into()))] {
            let before = page.clone();
            let before_error = error.to_string();
            assert_eq!(advance_header_page(&mut page, 5, Err(error)).unwrap_err().to_string(), before_error);
            assert_eq!(page, before);
        }
    }

    fn scope(epoch: u64) -> ChainHistoryScopeV1 {
        ChainHistoryScopeV1 { import_epoch: epoch, pruning_point: BlockHash::default() }
    }

    #[test]
    fn header_pages_do_not_cross_replacement_import_or_retention() {
        let root = BlockHash::from_u64_word(3);
        let original = Some((scope(4), root));
        assert!(check_header_scope(true, original, original).is_ok());
        assert!(check_header_scope(true, None, None).is_ok());
        for (current, next) in [(false, original), (true, None), (true, Some((scope(5), root))),
            (true, Some((scope(4), BlockHash::from_u64_word(7))))] {
            assert!(matches!(check_header_scope(current, original, next),
                Err(ProtocolError::ConsensusError(ConsensusError::History(HistoryReadV1::GenerationChanged, _)))));
        }
    }

    fn step(epoch: u64, n: u64) -> ChainAncestorSliceV1 {
        ChainAncestorSliceV1::Continue { scope: scope(epoch), authenticated_edges: n }
    }

    #[tokio::test]
    async fn header_range_releases_every_partial_session_and_keeps_the_final_verdict() {
        struct Lease<'a>(&'a Cell<bool>);
        impl Drop for Lease<'_> {
            fn drop(&mut self) { self.0.set(false); }
        }
        for final_verdict in [true, false] {
            let live = Cell::new(false);
            let mut answers = [step(1, 2), step(1, 4), ChainAncestorSliceV1::Complete(final_verdict)].into_iter();
            let mut calls = 0;
            let (lease, verdict) = authenticate_header_range(|prior| {
                assert!(!live.replace(true));
                assert_eq!(prior, (calls > 0).then_some(scope(1)));
                calls += 1;
                ready(Ok((Lease(&live), answers.next().unwrap())))
            }, || false).await.unwrap();
            assert_eq!((calls, verdict, live.get()), (3, final_verdict, true));
            drop(lease);
            assert!(!live.get());
        }
    }

    #[tokio::test]
    async fn header_range_rejects_stalled_or_changed_history_and_cancels_closed_routes() {
        for second in [step(1, 4), step(1, 3), step(2, 8), ChainAncestorSliceV1::LocalUnavailable("missing link".into())] {
            let mut answers = [step(1, 4), second].into_iter();
            let err = authenticate_header_range(|_| ready(Ok(((), answers.next().unwrap()))), || false).await.unwrap_err();
            assert!(matches!(err, ProtocolError::LocalNativeResourceUnavailable(_)));
        }
        let called = Cell::new(0);
        let err = authenticate_header_range(|_| {
            called.set(called.get() + 1);
            ready(Ok(((), step(1, 4))))
        }, || called.get() != 0).await.unwrap_err();
        assert!(matches!(err, ProtocolError::ConnectionClosed));
        assert_eq!(called.get(), 1);
        let invalid = authenticate_header_range::<(), _, _>(
            |_| ready(Err(ProtocolError::Other("invalid authenticated link"))), || false,
        ).await.unwrap_err();
        assert!(matches!(invalid, ProtocolError::Other("invalid authenticated link")));
    }
}
