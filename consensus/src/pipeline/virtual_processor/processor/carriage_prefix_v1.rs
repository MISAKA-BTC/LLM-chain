//! One process-local op 243 prefix. No header, state owner, replay lease,
//! snapshot or DB handle survives here. All other cursors use the normal walk.
use super::palw_historical_state_v1::PalwHistoricalViewV1;
use super::*;
use kaspa_consensus_core::{
    palw_fork_choice_commitment_v1::PalwForkChoiceOpeningV1, palw_state_carriage_rpc_v1::PALW_CARRIAGE_RPC_MIN_PAGE_BYTES_V1,
};

#[derive(Clone)]
pub(super) struct CarriageWindowV1 {
    pub(super) state_root: Hash64,
    pub(super) fork_choice: Option<PalwForkChoiceOpeningV1>,
    pub(super) total_bytes: u64,
    pub(super) bytes: Vec<u8>,
}

#[derive(PartialEq, Eq)]
struct Capture {
    block: BlockHash,
    parent: BlockHash,
    committed: Hash64,
    tip_root: Hash64,
    parent_root: Hash64,
    sequence: u64,
    generation: u64,
    view: PalwHistoricalViewV1,
}

pub(super) struct PrefixKeyV1 {
    capture: Capture,
    reader: Arc<()>,
}

impl PrefixKeyV1 {
    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.reader, &other.reader) && self.capture == other.capture
    }

    fn still_current(&self, vp: &VirtualStateProcessor) -> bool {
        let c = &self.capture;
        vp.carriage_prefix_key_v1(c.block, c.parent, c.committed).is_some_and(|now| self.matches(&now))
    }
}

#[derive(Default)]
pub(in crate::pipeline::virtual_processor) struct CarriagePrefixCacheV1 {
    entry: parking_lot::Mutex<Option<(PrefixKeyV1, CarriageWindowV1)>>,
    #[cfg(test)]
    pub(in crate::pipeline::virtual_processor) hits: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    pub(in crate::pipeline::virtual_processor) hit_probe: parking_lot::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl VirtualStateProcessor {
    // Any write, even a rewrite with identical roots, invalidates the entry.
    // A busy or incomplete capture only disables this optimization.
    pub(super) fn carriage_prefix_key_v1(&self, block: BlockHash, parent: BlockHash, committed: Hash64) -> Option<PrefixKeyV1> {
        let sequence = self.db.latest_sequence_number();
        let view = self.palw_historical_view_checked_v1().ok()?;
        let (generation, published) = self.lkg_virtual_state.load_versioned();
        if published.ghostdag_data.selected_parent != block
            || self.virtual_stores.try_read()?.state.get().ok()?.ghostdag_data.selected_parent != block
        {
            return None;
        }
        let store = self.palw_state_v2_store.try_read()?.clone();
        let reader = store.carriage_reader_v1(&self.db)?;
        let (tip, tip_root) = store.tip_key().ok()??;
        if tip != block || store.state_root_of(block).ok()? != tip_root {
            return None;
        }
        let parent_root = store.state_root_of(parent).ok()?;
        if self.db.latest_sequence_number() != sequence || self.lkg_virtual_state.load_versioned().0 != generation {
            return None;
        }
        let capture = Capture { block, parent, committed, tip_root, parent_root, sequence, generation, view };
        Some(PrefixKeyV1 { capture, reader })
    }

    pub(super) fn read_carriage_prefix_v1(&self, key: &PrefixKeyV1) -> Option<CarriageWindowV1> {
        let cache = &self.carriage_prefix_v1;
        let window = {
            let guard = cache.entry.try_lock()?;
            let (saved, window) = guard.as_ref()?;
            if !saved.matches(key) {
                return None;
            }
            window.clone()
        };
        #[cfg(test)]
        if let Some(probe) = cache.hit_probe.lock().take() {
            probe();
        }
        if !key.still_current(self) {
            return None;
        }
        #[cfg(test)]
        cache.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(window)
    }

    pub(super) fn remember_carriage_prefix_v1(&self, key: PrefixKeyV1, window: &CarriageWindowV1) {
        if window.state_root != key.capture.parent_root
            || window.bytes.len() != window.total_bytes.min(PALW_CARRIAGE_RPC_MIN_PAGE_BYTES_V1 as u64) as usize
            || !key.still_current(self)
        {
            return;
        }
        if let Some(mut guard) = self.carriage_prefix_v1.entry.try_lock() {
            *guard = Some((key, window.clone()));
        }
    }
}
