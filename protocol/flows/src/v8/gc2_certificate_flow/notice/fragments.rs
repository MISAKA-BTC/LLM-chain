//! Optional v8 transport for whole G2FAULT3 sources. No fragment or
//! transport digest is a notice, authentication, or consensus input.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::{
    notice::{Incoming, PREFIX},
    registration::release,
};
use kaspa_core::memory_budget::MemoryLease;
use std::sync::Mutex;
use tokio::sync::Semaphore;

pub(super) fn digest(bytes: &[u8]) -> Hash64 {
    kaspa_hashes::blake2b_512_keyed(PREFIX, bytes)
}

pub(super) fn part(raw: &Frame, id: Hash64, offset: usize, end: usize) -> Frame {
    Frame {
        original_block: raw.original_block.clone(),
        certificate: raw.certificate[offset..end].to_vec(),
        notice_total: raw.certificate.len() as u32,
        notice_offset: offset as u32,
        notice_digest: id.as_bytes().to_vec(),
    }
}

pub(super) struct Transfer {
    owner: Weak<dyn ConsensusApi>,
    pub(super) expected: Hash64,
    contract: &'static kaspa_consensus_core::palw_gc2::court_v3::registration::Release,
    _connection: MemoryLease,
}

impl Transfer {
    fn current(&self, api: &dyn ConsensusApi) -> bool {
        self.owner.upgrade().is_some_and(|pinned| std::ptr::addr_eq(&*pinned, api))
    }

    pub(super) fn matches(&self, api: &dyn ConsensusApi, row: &Pending) -> bool {
        self.current(api)
            && api.get_virtual_daa_score() >= self.contract.activation.from_daa
            && matches_source(self.contract.activation, self.contract.bounds, self.expected, row.original, &row.raw.certificate)
    }
}

fn matches_source(
    rules: kaspa_consensus_core::palw_gc2::court_v3::Activation,
    bounds: kaspa_consensus_core::palw_gc2::court_v3::notice::Bounds,
    expected: Hash64,
    original: Hash64,
    body: &[u8],
) -> bool {
    digest(body) == expected && Notice::read(body, rules, bounds).is_ok_and(|n| n.original() == original)
}

struct Assembly {
    incoming: Incoming,
    original: Hash64,
    transfer: Transfer,
    total: u32,
    touched: Instant,
    memory: Option<NativeDemandLeaseV1>,
    slot: OwnedSemaphorePermit,
    source: OwnedSemaphorePermit,
}

#[derive(Default)]
struct Buffer {
    partial: Option<Assembly>,
    ready: Option<Pending>,
}

struct Receiver {
    ctx: FlowContext,
    state: Mutex<Buffer>,
    source: Arc<Semaphore>,
}

pub(super) struct Inbox {
    source: Arc<Semaphore>,
    receiver: Option<Arc<Receiver>>,
}

impl Default for Inbox {
    fn default() -> Self {
        Self { source: Arc::new(Semaphore::new(1)), receiver: None }
    }
}

impl Inbox {
    pub(super) fn new(ctx: &FlowContext, router: &Arc<Router>) -> Self {
        let mut inbox = Self::default();
        if router.gc2_fragment_width_v3().is_none() {
            return inbox;
        }
        let receiver = Arc::new(Receiver { ctx: ctx.clone(), state: Mutex::default(), source: inbox.source.clone() });
        let weak = Arc::downgrade(&receiver);
        let route = Arc::downgrade(router);
        if router.set_gc2_fragment_sink_v3(move |part| {
            if let (Some(rx), Some(peer)) = (weak.upgrade(), route.upgrade()) {
                rx.receive(&peer, part, Instant::now());
            }
        }) {
            inbox.receiver = Some(receiver);
        }
        inbox
    }

    pub(super) fn source(&self) -> Option<OwnedSemaphorePermit> {
        self.source.clone().try_acquire_owned().ok()
    }

    pub(super) fn take(&self, now: Instant) -> Option<Pending> {
        let receiver = self.receiver.as_ref()?;
        let mut state = receiver.state.lock().ok()?;
        if state.partial.as_ref().is_some_and(|a| {
            now.saturating_duration_since(a.touched) >= IDLE_TTL
                || !a.transfer.owner.upgrade().is_some_and(|api| receiver.ctx.consensus_manager.is_current_consensus_v1(&*api))
        }) {
            state.partial = None;
        }
        state.ready.take().filter(|p| now.saturating_duration_since(p.received) < IDLE_TTL)
    }
}

impl Receiver {
    fn receive(&self, peer: &Router, piece: Frame, now: Instant) {
        let (Some(original), Some(expected)) = (hash(&piece.original_block), hash(&piece.notice_digest)) else { return };
        let Some(profile) = self.ctx.isolated_gc2_profile() else { return };
        let session = self.ctx.consensus().unguarded_session();
        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(_) => return,
        };
        if state.ready.is_some() {
            return;
        }
        let active = session.with_consensus_api_v1(|api| {
            if !self.ctx.consensus_manager.is_current_consensus_v1(api)
                || state.partial.as_ref().is_some_and(|a| !a.transfer.current(api))
            {
                return None;
            }
            let contract = release(profile, api.get_virtual_daa_score()).ok()??;
            Some((contract, contract.bounds.maximum(contract.activation.max_notice_bytes).ok()?))
        });
        let Some((contract, maximum)) = active else {
            state.partial = None;
            return;
        };
        let total = piece.notice_total;
        if piece.notice_offset == 0 {
            if state.partial.is_some() || total > maximum || !piece.certificate.starts_with(PREFIX) {
                return;
            }
            let Ok(source) = self.source.clone().try_acquire_owned() else { return };
            let Some(slot) = self.ctx.palw_prefix_history().try_notice_slot_v3() else { return };
            let cost = u64::from(total) + (size_of::<Assembly>() + size_of::<Pending>() + 64) as u64;
            let Some(connection) = peer.reserve_gc2_assembly_v3(cost) else { return };
            let Ok(memory) = reserve_native_pending_requests_v1(cost) else { return };
            let Ok(incoming) = Incoming::new(total, 1, u64::from(total)) else { return };
            let transfer = Transfer { owner: session.weak_consensus_api_v1(), expected, contract, _connection: connection };
            state.partial = Some(Assembly { incoming, original, transfer, total, touched: now, memory, slot, source });
        }
        let Some(mut a) = state.partial.take() else {
            return;
        };
        if (a.original, a.total, a.transfer.expected) != (original, total, expected)
            || now.saturating_duration_since(a.touched) >= IDLE_TTL
        {
            return;
        }
        // Each accumulator belongs to exactly one router. The native
        // assembler checks the next offset before touching the destination.
        let Ok(result) = a.incoming.append(original, total, piece.notice_offset, &piece.certificate) else {
            return;
        };
        if piece.notice_offset == 0 {
            if let Some(memory) = &a.memory {
                memory.materialized_v1();
            }
            a.transfer._connection.materialized();
        }
        if let Some(bytes) = result {
            let raw = Frame { original_block: piece.original_block, certificate: bytes, ..Default::default() };
            state.ready = Some(Pending {
                original,
                raw,
                received: now,
                next: now,
                _memory: a.memory,
                _slot: a.slot,
                _source: a.source,
                transfer: Some(a.transfer),
            });
        } else {
            a.touched = now;
            state.partial = Some(a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_gc2::court_v3::{
        Activation,
        notice::{Bounds, FIELDS},
    };
    #[test]
    fn transport_reassembles_the_exact_original_across_id_and_borsh_boundaries() {
        let h = Hash64::from_u64_word;
        let bounds = Bounds { fields: [1; FIELDS] };
        let rules = Activation {
            network: h(1),
            genesis: h(2),
            profile: h(3),
            rules: h(4),
            checkpoint: h(5),
            from_daa: 9,
            max_notice_bytes: bounds.maximum(u32::MAX).unwrap(),
        };
        let mut bytes = PREFIX.to_vec();
        for i in 1..=9 {
            bytes.extend_from_slice(h(i).as_byte_slice());
        }
        bytes.extend_from_slice(&[2, 0]);
        for i in 0..FIELDS {
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.push(i as u8);
        }
        let raw = Frame { original_block: h(7).as_byte_slice().to_vec(), certificate: bytes, ..Default::default() };
        let full = raw.certificate.len();
        let id = digest(&raw.certificate);
        for width in [8, 31, 64, 97, full - 1] {
            let mut pending = Incoming::new(full as u32, 1, full as u64).unwrap();
            assert!(pending.append(h(7), full as u32, width as u32, &[1]).is_err());
            for offset in (0..full).step_by(width) {
                let end = (offset + width).min(full);
                let piece = part(&raw, id, offset, end);
                assert_eq!(hash(&piece.notice_digest), Some(id));
                let next = pending.append(h(7), piece.notice_total, piece.notice_offset, &piece.certificate).unwrap();
                if end < full {
                    assert!(next.is_none());
                    assert!(pending.append(h(7), piece.notice_total, piece.notice_offset, &piece.certificate).is_err());
                } else {
                    let mut assembled = next.unwrap();
                    assert_eq!(assembled, raw.certificate);
                    assert!(matches_source(rules, bounds, id, h(7), &assembled));
                    assert!(!matches_source(rules, bounds, id, h(6), &assembled));
                    assembled[full - 1] ^= 0x80;
                    assert!(!matches_source(rules, bounds, id, h(7), &assembled));
                    assembled.pop();
                    assert!(!matches_source(rules, bounds, digest(&assembled), h(7), &assembled));
                }
            }
        }
    }
}
