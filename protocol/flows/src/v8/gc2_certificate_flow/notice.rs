//! Transport only. Single-frame originals are screened by the router,
//! assembled originals by the blocking worker. Only the selected-history
//! validator may persist a notice and authorize its one relay.
use super::*;
use crate::{
    flow_context::PROTOCOL_VERSION_PALW_PREFIX_HISTORY,
    palw_prefix_history::{IDLE_TTL, PalwPrefixHistoryBrokerV1, RETRY},
};
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_gc2::court_v3::{notice::Notice, registration::notice_frame_contract},
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
};
use std::{
    io::{self, ErrorKind},
    sync::Weak,
};
use tokio::sync::OwnedSemaphorePermit;

mod fragments;
use fragments::Transfer;
type Frame = pb::Gc2CertificateBroadcastMessage;

fn retain(raw: &Frame, overhead: usize) -> Option<Option<NativeDemandLeaseV1>> {
    let n = raw.certificate.capacity().checked_add(raw.original_block.capacity())?.checked_add(overhead)?;
    let memory = reserve_native_pending_requests_v1(n.try_into().ok()?).ok()?;
    if let Some(m) = &memory {
        m.materialized_v1();
    }
    Some(memory)
}

struct Pending {
    original: Hash64,
    raw: Frame,
    received: Instant,
    next: Instant,
    _memory: Option<NativeDemandLeaseV1>,
    _slot: OwnedSemaphorePermit,
    _source: OwnedSemaphorePermit,
    transfer: Option<Transfer>,
}

pub(super) struct NoticeQueue {
    pending: Option<Pending>,
    fragments: fragments::Inbox,
    relays: Vec<NoticeRelay>,
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Relay,
    Retry(Instant),
    Drop,
}

fn classify(result: io::Result<bool>, received: Instant, now: Instant) -> Next {
    match result {
        Ok(true) => Next::Relay,
        Err(e)
            if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound | ErrorKind::Interrupted)
                && (now + RETRY).saturating_duration_since(received) < IDLE_TTL =>
        {
            Next::Retry(now + RETRY)
        }
        _ => Next::Drop,
    }
}

impl NoticeQueue {
    pub(super) fn new(ctx: &FlowContext, router: &Arc<Router>) -> Self {
        let fragments = fragments::Inbox::new(ctx, router);
        Self { pending: None, fragments, relays: Vec::new() }
    }

    pub(super) fn offer(&mut self, broker: &PalwPrefixHistoryBrokerV1, original: Hash64, raw: Frame, cap: usize, now: Instant) {
        if original == Hash64::default() || raw.certificate.len() > cap || hash(&raw.original_block) != Some(original) {
            return;
        }
        self.expire(now);
        if self.pending.is_some() {
            return;
        }
        let Some(source) = self.fragments.source() else {
            return;
        };
        let Some(slot) = broker.try_notice_slot_v3() else { return };
        let Some(memory) = retain(&raw, size_of::<Pending>()) else { return };
        self.pending =
            Some(Pending { original, raw, received: now, next: now, _memory: memory, _slot: slot, _source: source, transfer: None });
    }

    fn expire(&mut self, now: Instant) {
        if self.pending.as_ref().is_some_and(|p| now.saturating_duration_since(p.received) >= IDLE_TTL) {
            self.pending = None;
        }
    }

    pub(super) async fn poll(&mut self, flow: &Gc2CertificateFlow, verified_at: &mut Instant, awaiting_certificate: bool) {
        let now = Instant::now();
        self.relays.retain_mut(|relay| {
            relay.poll(&flow.ctx, now);
            !relay.routes.is_empty()
        });
        self.expire(now);
        if self.pending.is_none() {
            self.pending = self.fragments.take(now);
        }
        if awaiting_certificate
            || self.pending.as_ref().is_none_or(|p| now < p.next)
            || now.saturating_duration_since(*verified_at) < PACE
        {
            return;
        }
        let Some(permit) = flow.ctx.palw_prefix_history().try_public_read_v1() else { return };
        let Some(row) = self.pending.take() else { return };
        *verified_at = now;
        let session = flow.ctx.consensus().unguarded_session();
        let owner = session.weak_consensus_api_v1();
        let manager = flow.ctx.consensus_manager.clone();
        // Move the leases with the bytes, including across cancellation of the flow.
        let (result, mut row) = session
            .spawn_blocking(move |api| {
                let _permit = permit;
                let result = if row.transfer.as_ref().is_some_and(|t| !t.matches(api, &row)) {
                    Err(ErrorKind::InvalidData.into())
                } else if !manager.is_current_consensus_v1(api) || api.is_consensus_in_transitional_ibd_state() {
                    Err(ErrorKind::WouldBlock.into())
                } else {
                    api.gc2_submit_notice_v3(row.original, &row.raw.certificate)
                };
                (result, row)
            })
            .await;
        match classify(result, row.received, Instant::now()) {
            Next::Retry(at) => {
                row.next = at;
                self.pending = Some(row);
            }
            Next::Relay => {
                if let Some(relay) = NoticeRelay::start(
                    &flow.ctx,
                    owner,
                    row.raw,
                    Some(&flow.router),
                    row._memory,
                    row.transfer.as_ref().map(|t| t.expected),
                ) {
                    self.relays.push(relay);
                }
            }
            Next::Drop => {}
        }
    }
}

struct Target<T> {
    router: Weak<T>,
    offset: usize,
    progress: Instant,
    permit: Option<OwnedSemaphorePermit>,
}

impl<T> Target<T> {
    fn new(router: &Arc<T>, progress: Instant) -> Self {
        Self { router: Arc::downgrade(router), offset: 0, progress, permit: None }
    }
}

fn retry_targets<T>(routes: &mut Vec<Target<T>>, mut defer: impl FnMut(&T, &mut Target<T>) -> bool) {
    routes.retain_mut(|target| target.router.upgrade().is_some_and(|router| defer(&router, target)));
}

fn needs_retry(error: &ProtocolError) -> bool {
    matches!(error, ProtocolError::LocalTransportCapacityUnavailable(_) | ProtocolError::OutgoingRouteCapacityReached(_))
}

// Only a failed reservation is retriable. A successful enqueue advances
// that target once and drops it immediately after the last fragment.
// Keep neither the old database nor a closing peer connection alive.
pub struct NoticeRelay {
    owner: Weak<dyn ConsensusApi>,
    raw: Frame,
    routes: Vec<Target<Router>>,
    digest: Option<Hash64>,
    next: Instant,
    _memory: Option<NativeDemandLeaseV1>,
    _routes_memory: Option<NativeDemandLeaseV1>,
    _slot: OwnedSemaphorePermit,
}

impl NoticeRelay {
    fn start(
        ctx: &FlowContext,
        owner: Weak<dyn ConsensusApi>,
        raw: Frame,
        source: Option<&Arc<Router>>,
        retained: Option<NativeDemandLeaseV1>,
        transfer_digest: Option<Hash64>,
    ) -> Option<Self> {
        let now = Instant::now();
        let mut routes = Vec::new();
        let api = owner.upgrade()?;
        if !ctx.consensus_manager.is_current_consensus_v1(&*api) {
            return None;
        }
        let limit = ctx.isolated_gc2_profile()?.manifest().certification.max_certificate_bytes as usize;
        let digest = (raw.certificate.len() > limit).then(|| transfer_digest.unwrap_or_else(|| fragments::digest(&raw.certificate)));
        for router in ctx.hub().routers_with_min_version(PROTOCOL_VERSION_PALW_PREFIX_HISTORY) {
            if source.is_some_and(|s| s.key() == router.key()) {
                continue;
            }
            let mut target = Target::new(&router, now);
            if digest.is_some() {
                if router.gc2_fragment_width_v3().is_some() {
                    routes.push(target);
                }
            } else if Self::defer(ctx, &*api, &router, &raw, None, &mut target) {
                routes.push(target);
            }
        }
        if routes.is_empty() {
            return None;
        }
        let slot = ctx.palw_prefix_history().try_deferred_relay_v3()?;
        let overhead = size_of::<Self>().checked_add(routes.capacity().checked_mul(size_of::<Target<Router>>())?)?;
        // Transfer the received frame's reservation. When a queue is full
        // we must not have to admit a second copy just to retain the first.
        let (memory, routes_memory) = if let Some(bytes) = retained {
            let extra = reserve_native_pending_requests_v1(overhead.try_into().ok()?).ok()?;
            if let Some(lease) = &extra {
                lease.materialized_v1();
            }
            (Some(bytes), extra)
        } else {
            (retain(&raw, overhead)?, None)
        };
        let mut relay = Self {
            owner,
            raw,
            routes,
            digest,
            next: if digest.is_some() { now } else { now + RETRY },
            _memory: memory,
            _routes_memory: routes_memory,
            _slot: slot,
        };
        relay.poll(ctx, now);
        (!relay.routes.is_empty()).then_some(relay)
    }

    fn defer(
        ctx: &FlowContext,
        api: &dyn ConsensusApi,
        router: &Router,
        raw: &Frame,
        digest: Option<Hash64>,
        target: &mut Target<Router>,
    ) -> bool {
        if router.is_closed() || !ctx.consensus_manager.is_current_consensus_v1(api) {
            return false;
        }
        // One preconstruction ticket per copy. Once enqueued, the router's
        // own transport lease covers the codec and socket queue.
        let end = if digest.is_some() {
            let Some(width) = router.gc2_fragment_width_v3() else {
                return false;
            };
            if target.permit.is_none() {
                target.permit = router.try_gc2_fragment_sender_v3();
                if target.permit.is_none() {
                    return true;
                }
            }
            if router.queued_outgoing_messages_v1() >= 2 {
                return true;
            }
            target.offset.saturating_add(width as usize).min(raw.certificate.len())
        } else {
            raw.certificate.len()
        };
        let Some(size) =
            (end - target.offset).checked_add(raw.original_block.len() + 64).and_then(|n| n.checked_add(size_of::<Frame>()))
        else {
            return false;
        };
        let Ok(copy) = reserve_native_pending_requests_v1(size as u64) else {
            return true;
        };
        let frame = match digest {
            None => raw.clone(),
            Some(id) => fragments::part(raw, id, target.offset, end),
        };
        let message = make_message!(Payload::Gc2CertificateBroadcast, frame);
        if let Some(lease) = &copy {
            lease.materialized_v1();
        }
        match router.prepare_enqueue(message) {
            Ok(send) => {
                if !router.is_closed() && ctx.consensus_manager.is_current_consensus_v1(api) {
                    send();
                    target.offset = end;
                    target.progress = Instant::now();
                    return end < raw.certificate.len();
                }
                false
            }
            Err(e) => needs_retry(&e),
        }
    }

    fn poll(&mut self, ctx: &FlowContext, now: Instant) {
        if now < self.next {
            return;
        }
        let Some(api) = self.owner.upgrade() else {
            self.routes.clear();
            return;
        };
        if self.digest.is_some()
            && !ctx.isolated_gc2_profile().is_some_and(|p| {
                kaspa_consensus_core::palw_gc2::court_v3::registration::release(p, api.get_virtual_daa_score())
                    .ok()
                    .flatten()
                    .is_some()
            })
        {
            self.routes.clear();
            return;
        }
        retry_targets(&mut self.routes, |router, target| {
            now.saturating_duration_since(target.progress) < IDLE_TTL
                && Self::defer(ctx, &*api, router, &self.raw, self.digest, target)
        });
        self.next = now + if self.digest.is_some() { PACE } else { RETRY };
    }
}

impl FlowContext {
    pub async fn drain_gc2_notice_relays_v3(&self, relays: &mut Vec<NoticeRelay>) {
        while !relays.is_empty() {
            tokio::time::sleep(PACE).await;
            relays.retain_mut(|relay| {
                relay.poll(self, Instant::now());
                !relay.routes.is_empty()
            });
        }
    }

    /// Called only by the selected owner on the exact already-accepted source.
    /// Shape filtering here is an outbound guard, never an acceptance decision.
    pub fn relay_selected_gc2_notice_v3(
        &self,
        owner: Weak<dyn ConsensusApi>,
        original: Hash64,
        certificate: Vec<u8>,
    ) -> Option<NoticeRelay> {
        let profile = self.isolated_gc2_profile()?;
        let (rules, bounds) = notice_frame_contract(profile)?;
        if Notice::read(&certificate, rules, bounds).ok()?.original() != original {
            return None;
        }
        NoticeRelay::start(
            self,
            owner,
            Frame { original_block: original.as_bytes().to_vec(), certificate, ..Default::default() },
            None,
            None,
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_prefix_history::MAX_CONCURRENT_PUBLIC_READS;

    #[test]
    fn missing_selected_history_retries_without_renewing_or_relaying_an_unverified_notice() {
        let at = Instant::now();
        for kind in [ErrorKind::WouldBlock, ErrorKind::NotFound, ErrorKind::Interrupted] {
            assert_eq!(classify(Err(kind.into()), at, at), Next::Retry(at + RETRY));
            assert_eq!(classify(Err(kind.into()), at, at + IDLE_TTL - RETRY), Next::Drop);
        }
        for kind in [ErrorKind::Unsupported, ErrorKind::InvalidData, ErrorKind::PermissionDenied] {
            assert_eq!(classify(Err(kind.into()), at, at), Next::Drop);
        }
        assert_eq!(classify(Ok(false), at, at + RETRY), Next::Drop);
        assert_eq!(classify(Ok(true), at, at + RETRY), Next::Relay);
    }

    #[test]
    fn parked_notice_never_takes_an_active_read_or_resets_its_first_arrival() {
        let broker = PalwPrefixHistoryBrokerV1::default();
        let mut queues = Vec::new();
        let original = Hash64::from_bytes([4; 64]);
        let at = Instant::now();
        let frame = |b| Frame { original_block: original.as_bytes().to_vec(), certificate: vec![b; 8], ..Default::default() };
        // Synthetic buffers exercise transport ownership only. Wire framing
        // and notice authentication are checked by the router and processor.
        for _ in 0..MAX_CONCURRENT_PUBLIC_READS {
            let mut q = NoticeQueue { pending: None, fragments: fragments::Inbox::default(), relays: Vec::new() };
            q.offer(&broker, original, frame(7), 7, at);
            assert!(q.pending.is_none());
            q.offer(&broker, original, frame(7), 8, at);
            q.offer(&broker, original, frame(8), 8, at + RETRY);
            let held = q.pending.as_ref().unwrap();
            assert_eq!(held.received, at);
            assert_eq!(held.raw.certificate, vec![7; 8]);
            queues.push(q);
        }
        assert!(broker.try_notice_slot_v3().is_none());
        let readers = (0..MAX_CONCURRENT_PUBLIC_READS).map(|_| broker.try_public_read_v1().unwrap()).collect::<Vec<_>>();
        assert!(broker.try_public_read_v1().is_none());
        queues[0].expire(at + IDLE_TTL);
        assert!(broker.try_notice_slot_v3().is_some());
        drop(readers);
        assert!(broker.try_public_read_v1().is_some());
    }

    #[test]
    fn only_unsent_targets_retry_and_reconnecting_does_not_inherit_a_route() {
        assert!(needs_retry(&ProtocolError::OutgoingRouteCapacityReached(String::new())));
        assert!(needs_retry(&ProtocolError::LocalTransportCapacityUnavailable(String::new())));
        assert!(!needs_retry(&ProtocolError::ConnectionClosed));
        let sent = Arc::new(0usize);
        let blocked = Arc::new(1usize);
        let lost = Arc::new(2usize);
        let now = Instant::now();
        let mut routes = vec![Target::new(&sent, now), Target::new(&blocked, now), Target::new(&lost, now)];
        let mut sends = [0; 3];
        retry_targets(&mut routes, |&id, _| {
            sends[id] += 1;
            id != 0
        });
        drop(lost);
        let _replacement = Arc::new(2usize);
        retry_targets(&mut routes, |&id, _| {
            sends[id] += 1;
            false
        });
        assert_eq!(sends, [1, 2, 1]);
        assert!(routes.is_empty());
    }
}
