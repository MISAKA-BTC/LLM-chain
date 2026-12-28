//! A DAG comparison can choose which endpoint to advance, but never supplies
//! an edge. If left is a DAG ancestor of right, right cannot be a strict
//! semantic ancestor of left. Otherwise left cannot be the join. Thus neither
//! cursor ever needs to read the parent of the common retention boundary.
use super::*;
use super::super::palw_historical_state_v1::HistoryGenerationChanged;
use kaspa_consensus_core::{api::ChainHistoryScopeV1, errors::consensus::HistoryReadV1 as Hold};
use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
use kaspa_consensus_core::palw_native_resource_v1::{NativeCoverageV1, NativeDemandLeaseV1};

#[derive(Clone, Copy, Eq, PartialEq)]
struct Query {
    from: BlockHash,
    retention: Option<BlockHash>,
    limit: Option<usize>,
}

struct Delta {
    left: BlockHash,
    right: BlockHash,
    tip: BlockHash,
    removed: Vec<BlockHash>,
    // Finalized ascending prefix, then a reverse ring of the earliest
    // additions in the current segment. Space is O(detachments + limit).
    added: Vec<BlockHash>,
    prefix: usize,
    head: usize,
    attaching: bool,
    extended: bool,
    owner: Option<NativeDemandLeaseV1>,
    charged: u64,
}

fn reserve_slot(
    rows: &mut Vec<BlockHash>, owner: &mut Option<NativeDemandLeaseV1>, charged: &mut u64,
    other_capacity: usize,
) -> io::Result<()> {
    if rows.len() < rows.capacity() { return Ok(()); }
    let next = rows.len().max(2).checked_mul(2).ok_or_else(|| pending("history capacity overflow"))?;
    let bytes = next.checked_add(other_capacity)
        .and_then(|n| n.checked_add(rows.capacity())) // simultaneous old and new allocation
        .and_then(|n| n.checked_mul(std::mem::size_of::<BlockHash>()))
        .and_then(|n| u64::try_from(n).ok()).ok_or_else(|| pending("history byte overflow"))?;
    if bytes > *charged {
        if let Some(lease) = owner.as_mut() {
            lease.grow_pending_memory_v1(bytes - *charged).map_err(pending)?;
        }
        *charged = bytes;
    }
    rows.try_reserve_exact(next - rows.len()).map_err(|err|
        crate::model::stores::gc2_bootstrap::recovery::availability::Wait::Memory.error(err))?;
    if let Some(lease) = owner { lease.materialized_v1(); }
    Ok(())
}

impl Delta {
    fn new(from: BlockHash, to: BlockHash) -> io::Result<Self> {
        let owner = reserve_native_pending_requests_v1(std::mem::size_of::<Entry>() as u64)
            .map_err(pending)?;
        if let Some(lease) = &owner { lease.materialized_v1(); }
        Ok(Self { left: from, right: to, tip: to, removed: Vec::new(), added: Vec::new(),
            prefix: 0, head: 0, attaching: false, extended: false, owner, charged: 0 })
    }

    // Keep the already charged buffers. Replacing the entire walk would
    // need an additional lease while the old allocation is still alive.
    fn reset(&mut self, from: BlockHash, to: BlockHash) {
        self.left = from;
        self.right = to;
        self.tip = to;
        self.removed.clear();
        self.added.clear();
        self.prefix = 0;
        self.head = 0;
        self.attaching = false;
        self.extended = false;
    }

    fn record_right(&mut self, limit: Option<usize>) -> io::Result<()> {
        if self.added.len() < limit.unwrap_or(usize::MAX) {
            reserve_slot(&mut self.added, &mut self.owner, &mut self.charged, self.removed.capacity())?;
            self.added.push(self.right);
        } else if self.added.len() > self.prefix {
            self.added[self.prefix + self.head] = self.right;
            self.head = (self.head + 1) % (self.added.len() - self.prefix);
        }
        self.attaching = true;
        Ok(())
    }

    fn seal(&mut self) {
        let tail = &mut self.added[self.prefix..];
        tail.rotate_left(self.head);
        tail.reverse();
        self.head = 0;
        self.prefix = self.added.len();
    }

    fn advance(
        &mut self, query: Query, to: BlockHash, remaining: &mut u32,
        mut ancestor: impl FnMut(BlockHash, BlockHash) -> io::Result<bool>,
        mut parent: impl FnMut(BlockHash) -> io::Result<BlockHash>,
    ) -> io::Result<bool> {
        // A frozen segment can survive tip growth. A DAG relation only
        // licenses continuing the search. Require an accepted chain back to
        // the exact previous tip before publishing any retained prefix.
        if self.tip != to && !ancestor(self.tip, to)? {
            self.reset(query.from, to);
        }
        loop {
            if self.left == self.right {
                self.seal();
                if self.tip == to { return Ok(true); }
                if !self.attaching && !self.removed.is_empty() {
                    // A new tip could reattach part of the old removal list.
                    self.reset(query.from, to);
                } else {
                    self.left = self.tip;
                    self.tip = to;
                    self.right = to;
                    self.extended = true;
                }
                continue;
            }
            if *remaining == 0 { return Ok(false); }
            let right_first = ancestor(self.left, self.right)?;
            if self.extended && !right_first {
                // Raw DAG ancestry did not survive the SecurityParent walk.
                self.reset(query.from, to);
                continue;
            }
            let at = if right_first { self.right } else { self.left };
            if query.retention == Some(at) {
                return Err(invalid("GC2 branch leaves the accepted retention boundary"));
            }
            *remaining -= 1;
            let next = parent(at)?;
            if next == BlockHash::default() || next == at || !ancestor(next, at)? {
                return Err(invalid("semantic edge is not a strict DAG ancestor"));
            }
            if right_first {
                self.record_right(query.limit)?;
                self.right = next;
            } else {
                reserve_slot(&mut self.removed, &mut self.owner, &mut self.charged, self.added.capacity())?;
                self.removed.push(at);
                self.left = next;
            }
        }
    }

    fn finish(self) -> LedgerChainPathV1 {
        LedgerChainPathV1 { path: ChainPath { removed: self.removed, added: self.added }, _owner: self.owner }
    }
}

struct Entry {
    query: Query,
    bound_target: Option<BlockHash>,
    walk: Delta,
    stalled: bool,
    used: std::time::Instant,
}

fn discard_on_error(error: Hold, frozen: bool) -> bool {
    matches!(error, Hold::Interrupted | Hold::InvalidData | Hold::GenerationChanged)
        || (frozen && error == Hold::Source)
}

// Wallet and POSITION read IDs and full groups separately. Without a
// second delivery, either request could consume the other's last slice.
// Retain at most one *completed*, bounded public path, never transaction
// bodies, caller input, an unbounded repair, or a partially verified walk.
struct PairedPage {
    query: Query,
    sink: BlockHash,
    generation: u64,
    saved: std::time::Instant,
    bytes: u64,
    result: LedgerChainPathV1,
}

impl PairedPage {
    fn copy(
        entry: &Entry, generation: u64,
        reserve: impl FnOnce(u64) -> Result<Option<NativeDemandLeaseV1>, NativeCoverageV1>,
    ) -> io::Result<Self> {
        let path = &entry.walk;
        let bytes = path.added.len().checked_add(path.removed.len())
            .and_then(|n| n.checked_mul(std::mem::size_of::<BlockHash>()))
            .and_then(|n| n.checked_add(std::mem::size_of::<Self>()))
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| Wait::Memory.error("paired history page size overflow"))?;
        let owner = reserve(bytes).map_err(pending)?;
        let copy = |rows: &[BlockHash]| -> io::Result<Vec<BlockHash>> {
            let mut out = Vec::new();
            out.try_reserve_exact(rows.len()).map_err(|err| Wait::Memory.error(err))?;
            out.extend_from_slice(rows);
            Ok(out)
        };
        let result = ChainPath { added: copy(&path.added)?, removed: copy(&path.removed)? };
        if let Some(lease) = &owner { lease.materialized_v1(); }
        Ok(Self { query: entry.query, sink: path.tip, generation, saved: std::time::Instant::now(), bytes,
            result: LedgerChainPathV1 { path: result, _owner: owner } })
    }
}

#[derive(Default)]
pub(in super::super) struct ReaderPaths {
    scope: Option<(Option<Hash64>, ChainHistoryScopeV1)>,
    entries: [Option<Entry>; 11],
    paired: Option<PairedPage>,
}
impl ReaderPaths {
    // Keep the sealed walk until both projections can be delivered. Otherwise
    // retrying V1 after V2 ran out of slices would consume every completion.
    fn deliver(
        &mut self, index: usize, resumed: bool, publication: Option<u64>,
        reserve: impl FnOnce(u64) -> Result<Option<NativeDemandLeaseV1>, NativeCoverageV1>,
        current: impl FnOnce() -> bool,
    ) -> io::Result<LedgerChainPathV1> {
        let entry = self.entries[index].as_ref().expect("completed reader slot");
        let paired = if resumed && entry.query.retention.is_some() && entry.query.limit.is_some()
            && (!entry.walk.added.is_empty() || !entry.walk.removed.is_empty())
            && let Some(version) = publication
        {
            self.paired = None;
            match PairedPage::copy(entry, version, reserve) {
                Ok(page) => Some(page),
                Err(error) => {
                    if Wait::classify(&error) == Some(Wait::Memory) { self.release_for_capacity(Some(index)); }
                    return Err(error);
                }
            }
        } else { None };
        if !current() { return Err(pending(HistoryGenerationChanged)); }
        if paired.is_some() { self.paired = paired; }
        Ok(self.entries[index].take().expect("completed reader slot").walk.finish())
    }

    fn take_paired(
        &mut self, query: Query, sink: BlockHash, generation: u64, check: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Option<LedgerChainPathV1>> {
        if self.paired.as_ref().is_none_or(|page|
            page.generation != generation || page.sink != sink || page.query != query)
        {
            return Ok(None);
        }
        // A transient view-lock refusal must not consume the second delivery.
        check()?;
        Ok(self.paired.take().map(|p| p.result))
    }

    fn expire(&mut self) {
        if self.paired.as_ref().is_some_and(|p| p.saved.elapsed().as_secs() >= 300) { self.paired = None; }
        for entry in &mut self.entries {
            if entry.as_ref().is_some_and(|e| e.used.elapsed().as_secs() >= 300) { *entry = None; }
        }
    }

    fn release_for_capacity(&mut self, protected: Option<usize>) {
        if self.paired.take().is_some() { return; }
        let victim = self.entries.iter().enumerate()
            .filter(|(i, row)| Some(*i) != protected && row.as_ref().is_some_and(|r| r.stalled))
            .min_by_key(|(_, row)| row.as_ref().map(|r| r.used))
            .map(|(i, _)| i);
        if let Some(index) = victim { self.entries[index] = None; }
    }

    fn select(&mut self, scope: (Option<Hash64>, ChainHistoryScopeV1), query: Query, bound_target: Option<BlockHash>) -> Option<usize> {
        if self.scope != Some(scope) {
            *self = Self { scope: Some(scope), ..Default::default() };
        }
        self.expire();
        // Keep three ordinary repair inputs and the schedule reader
        // independent of concurrent public RPC queries.
        let range = match (query.retention, bound_target) {
            (Some(_), _) => 0..4,
            (None, Some(_)) => 4..7,
            (None, None) => 7..11,
        };
        range.clone().find(|&i| self.entries[i].as_ref().is_some_and(|e|
                e.query == query && e.bound_target == bound_target))
            // Round-robin polling of more queries than slots must never
            // evict every in-flight query before its next slice.
            .or_else(|| range.clone().find(|&i| self.entries[i].is_none()))
            // Missing materials or a repeatedly denied reservation cannot
            // hold all slots indefinitely. Keep productive siblings.
            .or_else(|| range.filter(|&i| self.entries[i].as_ref().is_some_and(|e| e.stalled))
                .min_by_key(|&i| self.entries[i].as_ref().map(|e| e.used)))
    }
}

impl VirtualStateProcessor {
    pub(crate) fn gc2_expire_reader_paths_v1(&self) {
        self.palw_history_replays.expire();
        if let Some(mut routes) = self.gc2_ancestry.try_lock() { routes.expire(); }
        if let Some(mut cache) = self.gc2_reader_paths.try_lock() { cache.expire(); }
    }

    /// Diagnostic only. Never publish an incomplete path or turn a busy
    /// workspace into an observed zero. The scope can predate the live view.
    pub(crate) fn gc2_reader_status_v1(&self) -> Option<serde_json::Value> {
        let cache = self.gc2_reader_paths.try_lock()?;
        let count = cache.entries.iter().flatten().count();
        let bytes = cache.entries.iter().flatten().fold(0u64, |n, e| n.saturating_add(e.walk.charged));
        let bytes = bytes.saturating_add(cache.paired.as_ref().map_or(0, |p| p.bytes));
        let scope = cache.scope.map(|(_, view)| view);
        Some(serde_json::json!({
            "detached": self.palw_history_replays.status(),
            "active":count, "stalled":cache.entries.iter().flatten().filter(|e| e.stalled).count(), "pairedPage":cache.paired.is_some(), "slots":cache.entries.len(), "vectorReservationBytes":bytes,
            "importEpoch":scope.map(|v| v.import_epoch), "pruningPoint":scope.map(|v| v.pruning_point)
        }))
    }

    pub(in super::super) fn gc2_reader_delta_v1(
        &self, retention: Option<BlockHash>, from: BlockHash, to: BlockHash, limit: Option<usize>,
    ) -> io::Result<LedgerChainPathV1> {
        let profile = self.native_redemption_params_v33.isolated_gc2_profile();
        let view = self.palw_historical_view_checked_v1()?;
        let query = Query { from, retention, limit };
        let mut remaining = profile.map_or_else(
            || self.native_redemption_params_v33.pruning_depth().saturating_mul(2).saturating_add(2).min(u32::MAX as u64) as u32,
            |p| p.manifest().history.max_parent_reads,
        );
        let mut paths = self.gc2_reader_paths.try_lock().ok_or_else(|| pending("GC2 history reader busy"))?;
        let bound_target = (retention.is_none() && limit.is_none()).then_some(to);
        // select invalidates the paired page on profile/epoch/pruning changes,
        // even if all ordinary slots are already occupied by other queries.
        let index = paths.select((profile.map(|p| p.id()), view.chain_history_scope_v1()), query, bound_target);
        let publication = retention.map(|_| self.lkg_virtual_state.load_versioned().0);
        let generation = limit.and(publication);
        if let Some(version) = generation {
            self.check_shutdown_boundary().map_err(|_| Error::from(ErrorKind::Interrupted))?;
            if let Some(page) = paths.take_paired(query, to, version, || {
                self.check_palw_historical_view_v1(&view)?;
                if self.lkg_virtual_state.load_versioned().0 != version {
                    return Err(pending(HistoryGenerationChanged));
                }
                Ok(())
            })? { return Ok(page); }
            // Do not starve fresh walks with a stale reservation.
            if paths.paired.as_ref().is_some_and(|p| p.generation != version || p.sink != to) {
                paths.paired = None;
            }
        }
        let index = index.ok_or_else(|| Wait::Memory.error("history reader slots busy"))?;
        let resumed = paths.entries[index].as_ref().is_some_and(|e| e.query == query && e.bound_target == bound_target);
        if !resumed {
            if let Some(root) = retention {
                let header = self.headers_store.get_header(from).map_err(reader_store_io_error)?;
                check_history_header_v1(&header, from)?;
                let accepted = if let Some(profile) = profile.filter(|p| p.active_at(header.daa_score)) {
                    self.gc2_route_budget_v1(profile, root, from, false, view, &mut remaining)?.distance.is_some()
                } else {
                    self.gc2_is_chain_ancestor_inner_checked_v1(root, from)?
                };
                if !accepted { return Err(invalid("GC2 queried block is outside retained history")); }
            }
            paths.entries[index] = None;
            let walk = Delta::new(from, to).inspect_err(|error| {
                if Wait::classify(error) == Some(Wait::Memory) {
                    paths.release_for_capacity(None);
                }
            })?;
            paths.entries[index] = Some(Entry { query, bound_target, walk, stalled: false, used: std::time::Instant::now() });
        }
        let slot = &mut paths.entries[index];
        let entry = slot.as_mut().expect("initialized reader slot");
        let before = (entry.walk.left, entry.walk.right, entry.walk.tip);
        let result = (|| {
            self.check_shutdown_boundary().map_err(|_| Error::from(ErrorKind::Interrupted))?;
            for block in [from, to] {
                let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
                check_history_header_v1(&header, block)?;
                if !profile.is_some_and(|p| p.active_at(header.daa_score)) && header.version == GC2_HEADER_VERSION {
                    return Err(invalid("v3 history endpoint precedes activation"));
                }
            }
            let done = entry.walk.advance(query, to, &mut remaining,
                |a,b| self.reachability_service.try_is_dag_ancestor_of(a,b).map_err(reachability_error),
                |at| {
                    self.check_shutdown_boundary().map_err(|_| Error::from(ErrorKind::Interrupted))?;
                    self.gc2_security_parent_inner_checked_v1(at)
                })?;
            if done && !entry.walk.attaching {
                // The target was the join. It was never read as a child.
                let header = self.headers_store.get_header(to).map_err(reader_store_io_error)?;
                if profile.is_some_and(|p| p.active_at(header.daa_score)) {
                    if remaining == 0 { return Ok(false); }
                    self.gc2_accepted_link_inner_checked_v1(to)?;
                }
            }
            Ok(done)
        })();
        // The old tip can be a raw merge parent even when its unavailable
        // branch is absent from the newly accepted chain. Never block the
        // new request indefinitely on that frozen segment.
        let obsolete = entry.walk.tip != to;
        let advanced = before != (entry.walk.left, entry.walk.right, entry.walk.tip);
        entry.stalled = result.is_err() && !advanced;
        if advanced { entry.used = std::time::Instant::now(); }
        if let Err(e) = self.check_palw_historical_view_v1(&view) {
            // A lock or reservation refusal proves no scope change. Keep
            // verified progress until the next checked scope comparison.
            if matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::Interrupted)
                || e.get_ref().is_some_and(|x| x.is::<super::super::palw_historical_state_v1::HistoryGenerationChanged>())
            {
                *slot = None;
            }
            return Err(e);
        }
        match result {
            Ok(true) => {
                // Selection can be republished at the same sink. Keep only
                // the sealed semantic walk, never a stale paired response.
                // A changed import/profile/pruning scope clears it on entry.
                if publication.is_some_and(|v| self.lkg_virtual_state.load_versioned().0 != v) {
                    return Err(pending(HistoryGenerationChanged));
                }
                paths.deliver(index, resumed, publication, reserve_native_pending_requests_v1, || {
                    publication.is_none_or(|v| self.lkg_virtual_state.load_versioned().0 == v)
                })
            }
            Ok(false) => Err(pending(HistoricalPathTooLong)),
            Err(e) => {
                let reason = Self::history_read_kind_v1(&e);
                if discard_on_error(reason, obsolete) { *slot = None; }
                if reason == Hold::Memory { paths.release_for_capacity(Some(index)); }
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(id: u64) -> BlockHash { Hash64::from_u64_word(id) }
    fn rows() -> BTreeMap<BlockHash, BlockHash> {
        (2..=20).map(|n| (h(n), h(n-1))).chain([(h(22), h(21)), (h(21), h(1)), (h(23), h(21))]).collect()
    }
    fn ancestor(a: BlockHash, mut b: BlockHash) -> io::Result<bool> {
        let graph = rows();
        while a != b {
            let Some(next) = graph.get(&b) else { return Ok(false) };
            b = *next;
        }
        Ok(true)
    }
    fn parent(block: BlockHash) -> io::Result<BlockHash> {
        rows().get(&block).copied().ok_or_else(|| invalid("read below pruning point"))
    }

    #[test]
    fn gc2_reader_slices_keep_all_detachments_and_earliest_additions() {
        for budget in [1, 3, 4, 5, 16] {
            for distance in [3, 4, 5, 16] {
                for cap in [None, Some(0), Some(1), Some(3)] {
                    let q = Query { from: h(22), retention: Some(h(1)), limit: cap };
                    let to = h(distance - 1);
                    let mut delta = Delta::new(q.from, to).unwrap();
                    let mut total = 0;
                    for _ in 0..distance {
                        let mut left = budget;
                        let done = delta.advance(q, to, &mut left, ancestor, parent).unwrap();
                        total += u64::from(budget - left);
                        assert_eq!(done, total == distance);
                        if done { break; }
                    }
                    assert_eq!(total, distance);
                    let result = delta.finish();
                    assert_eq!(result.removed, vec![h(22), h(21)]);
                    assert_eq!(result.added, (2..distance).map(h).take(cap.unwrap_or(usize::MAX)).collect::<Vec<_>>());
                }
            }
        }
    }

    #[test]
    fn gc2_reader_missing_parent_and_tip_growth_keep_only_verified_segments() {
        let q = Query { from: h(1), retention: Some(h(1)), limit: Some(12) };
        let mut delta = Delta::new(q.from, h(9)).unwrap();
        let mut budget = 12;
        let err = delta.advance(q, h(9), &mut budget, ancestor, |id| {
            if id == h(6) { Err(pending("missing")) } else { parent(id) }
        }).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::WouldBlock);
        assert_eq!(delta.right, h(6));
        let mut read = Vec::new();
        for to in [h(12), h(15), h(15), h(15)] {
            let mut left = 3;
            let done = delta.advance(q, to, &mut left, ancestor, |id| {
                read.push(id);
                parent(id)
            }).unwrap();
            if done { break; }
        }
        assert_eq!(delta.left, delta.right);
        assert_eq!(read.len(), 11);
        assert_eq!(delta.finish().added, (2..=13).map(h).collect::<Vec<_>>());
    }

    #[test]
    fn gc2_reader_reorg_even_with_dag_overlap_discards_old_tip() {
        let q = Query { from: h(22), retention: Some(h(1)), limit: Some(1) };
        let mut delta = Delta::new(q.from, h(5)).unwrap();
        let mut one = 1;
        assert!(!delta.advance(q, h(5), &mut one, ancestor, parent).unwrap());
        let mut left = 20;
        assert!(delta.advance(q, h(23), &mut left, |a,b| {
            if a == h(5) && b == h(23) { Ok(true) } else { ancestor(a,b) }
        }, parent).unwrap());
        let path = delta.finish();
        assert_eq!(path.removed, vec![h(22)]);
        assert_eq!(path.added, vec![h(23)]);
    }

    #[test]
    fn gc2_reader_slots_isolate_repairs_schedule_epoch_point_and_profile() {
        let mut cache = ReaderPaths::default();
        let view = ChainHistoryScopeV1 { import_epoch: 1, pruning_point: h(1) };
        let scope = (Some(h(42)), view);
        let ordinary = Query { from: h(2), retention: Some(h(1)), limit: Some(1) };
        let repair = Query { from: h(2), retention: None, limit: None };
        let schedule = Query { limit: Some(1), ..repair };
        for (query, bound, index) in [(repair, Some(h(9)), 4), (schedule, None, 7),
            (ordinary, None, 0), (Query { from: h(3), ..ordinary }, None, 1)] {
            assert_eq!(cache.select(scope, query, bound), Some(index));
            cache.entries[index] = Some(Entry { query, bound_target: bound, stalled: false,
                walk: Delta::new(query.from, h(9)).unwrap(), used: std::time::Instant::now() });
        }
        assert_eq!(cache.select(scope, repair, Some(h(8))), Some(5));
        assert_eq!(cache.select(scope, ordinary, None), Some(0));
        for n in 4..=5 {
            let q = Query { from: h(n), ..ordinary };
            let pos = cache.select(scope, q, None).unwrap();
            cache.entries[pos] = Some(Entry { query: q, bound_target: None,
                walk: Delta::new(q.from, h(9)).unwrap(), stalled: false, used: std::time::Instant::now() });
        }
        assert_eq!(cache.select(scope, Query { from: h(6), ..ordinary }, None), None);
        assert_eq!(cache.select(scope, ordinary, None), Some(0));
        assert_eq!(cache.select(scope, Query { from: h(5), ..schedule }, None), Some(8));
        for next in [(scope.0, ChainHistoryScopeV1 { import_epoch: 2, ..view }),
            (scope.0, ChainHistoryScopeV1 { import_epoch: 2, pruning_point: h(4) }),
            (Some(h(43)), ChainHistoryScopeV1 { import_epoch: 2, pruning_point: h(4) })] {
            assert_eq!(cache.select(next, ordinary, None), Some(0));
            assert!(cache.entries.iter().all(Option::is_none));
            cache.entries[0] = Some(Entry { query: ordinary, bound_target: None,
                walk: Delta::new(ordinary.from, h(9)).unwrap(), stalled: false, used: std::time::Instant::now() });
        }
        cache.entries[0].as_mut().unwrap().used -= std::time::Duration::from_secs(301);
        cache.expire();
        assert!(cache.entries[0].is_none());
    }

    #[test]
    fn gc2_reader_admits_past_stalled_sources_and_keeps_productive_or_protected_slots() {
        let mut cache = ReaderPaths::default();
        let scope = (Some(h(42)), ChainHistoryScopeV1 { import_epoch: 7, pruning_point: h(1) });
        let q = |n| Query { from: h(n), retention: Some(h(1)), limit: Some(1) };
        for n in 2..6 {
            let query = q(n);
            let index = cache.select(scope, query, None).unwrap();
            cache.entries[index] = Some(Entry { query, bound_target: None, stalled: false,
                walk: Delta::new(query.from, h(9)).unwrap(), used: std::time::Instant::now() });
        }
        assert_eq!(cache.select(scope, q(6), None), None);
        cache.entries[1].as_mut().unwrap().stalled = true;
        assert_eq!(cache.select(scope, q(6), None), Some(1));
        cache.release_for_capacity(Some(1));
        assert!(cache.entries[1].is_some());
        cache.release_for_capacity(None);
        assert!(cache.entries[1].is_none());
        assert_eq!(cache.entries.iter().flatten().count(), 3);
        for reason in [Hold::Memory, Hold::Storage, Hold::Unavailable, Hold::Continue] {
            assert!(!discard_on_error(reason, true));
        }
        assert!(discard_on_error(Hold::Source, true));
        assert!(!discard_on_error(Hold::Source, false));
        for reason in [Hold::Interrupted, Hold::InvalidData, Hold::GenerationChanged] {
            assert!(discard_on_error(reason, false));
        }
    }

    #[test]
    fn gc2_sealed_reader_retries_same_sink_or_extends_after_publication_change() {
        let q = Query { from: h(22), retention: Some(h(1)), limit: Some(3) };
        let mut walk = Delta::new(q.from, h(18)).unwrap();
        let mut remaining = 19;
        assert!(walk.advance(q, h(18), &mut remaining, ancestor, parent).unwrap());
        assert_eq!(remaining, 0);
        assert!(walk.advance(q, h(18), &mut remaining, ancestor, |_| panic!("reread sealed path")).unwrap());
        for _ in 0..2 {
            let mut one = 1;
            let done = walk.advance(q, h(20), &mut one, ancestor, parent).unwrap();
            assert_eq!(one, 0);
            assert_eq!(done, walk.right == h(18));
        }
        assert_eq!(walk.left, walk.right);
        let result = walk.finish();
        assert_eq!(result.removed, vec![h(22), h(21)]);
        assert_eq!(result.added, vec![h(2), h(3), h(4)]);
    }

    #[test]
    fn paired_rpc_page_delivers_only_a_completed_identical_public_query_once() {
        let q = Query { from: h(22), retention: Some(h(1)), limit: Some(3) };
        let mut walk = Delta::new(q.from, h(20)).unwrap();
        let mut slices = 0;
        loop {
            let mut budget = 3;
            slices += 1;
            if walk.advance(q, h(20), &mut budget, ancestor, parent).unwrap() { break; }
            assert!(slices < 8);
        }
        assert_eq!(slices, 7);
        let entry = Entry { query: q, bound_target: None, walk, stalled: false, used: std::time::Instant::now() };
        let scope = (Some(h(42)), ChainHistoryScopeV1 { import_epoch: 1, pruning_point: h(1) });
        let mut cache = ReaderPaths::default();
        assert_eq!(cache.select(scope, q, None), Some(0));
        let save = || Some(PairedPage::copy(&entry, 7, reserve_native_pending_requests_v1).unwrap());
        cache.paired = save();
        for other in [Query { from: h(21), ..q }, Query { limit: Some(2), ..q }, Query { retention: Some(h(3)), ..q }] {
            assert!(cache.take_paired(other, h(20), 7, || unreachable!()).unwrap().is_none());
        }
        assert!(cache.take_paired(q, h(19), 7, || unreachable!()).unwrap().is_none());
        assert!(cache.take_paired(q, h(20), 8, || unreachable!()).unwrap().is_none());
        let second = cache.take_paired(q, h(20), 7, || Ok(())).unwrap().unwrap();
        assert_eq!(second.removed, vec![h(22), h(21)]);
        assert_eq!(second.added, vec![h(2), h(3), h(4)]);
        assert!(cache.take_paired(q, h(20), 7, || Ok(())).unwrap().is_none());
        cache.paired = save();
        cache.paired.as_mut().unwrap().saved -= std::time::Duration::from_secs(301);
        cache.expire();
        assert!(cache.paired.is_none());
        cache.paired = save();
        assert_eq!(cache.select((scope.0, ChainHistoryScopeV1 { import_epoch: 2, ..scope.1 }), q, None), Some(0));
        assert!(cache.paired.is_none());
        for (query, resumed) in [(Query { retention: None, ..q }, true), (Query { limit: None, ..q }, true), (q, false)] {
            let mut walk = Delta::new(query.from, h(20)).unwrap();
            let mut budget = 32;
            assert!(walk.advance(query, h(20), &mut budget, ancestor, parent).unwrap());
            cache.entries[0] = Some(Entry { query, bound_target: None, walk, stalled: false, used: std::time::Instant::now() });
            cache.deliver(0, resumed, Some(7), |_| panic!("unpaired read copied"), || true).unwrap();
            assert!(cache.paired.is_none());
        }
    }

    #[test]
    fn paired_rpc_memory_wait_keeps_the_sealed_fork_until_both_reads_can_finish() {
        let scope = (Some(h(42)), ChainHistoryScopeV1 { import_epoch: 1, pruning_point: h(1) });
        let q = Query { from: h(22), retention: Some(h(1)), limit: Some(3) };
        let mut cache = ReaderPaths::default();
        let index = cache.select(scope, q, None).unwrap();
        let mut walk = Delta::new(q.from, h(20)).unwrap();
        for step in 1..=21 {
            let mut budget = 1;
            let done = walk.advance(q, h(20), &mut budget, ancestor, parent).unwrap();
            assert_eq!(done, step == 21);
        }
        cache.entries[index] = Some(Entry { query: q, bound_target: None, walk,
            stalled: false, used: std::time::Instant::now() });
        for _ in 0..2 {
            let error = cache.deliver(index, true, Some(7), |bytes| {
                assert_eq!(bytes as usize, std::mem::size_of::<PairedPage>() + 5 * std::mem::size_of::<BlockHash>());
                Err(NativeCoverageV1::unsupported::<PairedPage>("paired history", "reservation refused"))
            }, || true).err().unwrap();
            assert_eq!(error.kind(), ErrorKind::WouldBlock);
            assert_eq!(VirtualStateProcessor::history_read_kind_v1(&error), Hold::Memory);
            assert!(cache.paired.is_none());
            assert_eq!(cache.select(scope, q, None), Some(index));
            let sealed = &mut cache.entries[index].as_mut().unwrap().walk;
            let mut budget = 1;
            assert!(sealed.advance(q, h(20), &mut budget, ancestor, |_| panic!("restarted fork")).unwrap());
            assert_eq!(budget, 1);
        }
        // A new publication during allocation cannot publish either result.
        let changed = cache.deliver(index, true, Some(7), reserve_native_pending_requests_v1, || false).err().unwrap();
        assert_eq!(VirtualStateProcessor::history_read_kind_v1(&changed), Hold::GenerationChanged);
        assert!(cache.paired.is_none());
        assert!(cache.entries[index].is_some());
        let first = cache.deliver(index, true, Some(8), reserve_native_pending_requests_v1, || true).unwrap();
        assert!(cache.entries[index].is_none());
        assert_eq!(first.removed, vec![h(22), h(21)]);
        assert_eq!(first.added, vec![h(2), h(3), h(4)]);
        let busy = cache.take_paired(q, h(20), 8, || Err(pending("metadata lock"))).err().unwrap();
        assert_eq!(busy.kind(), ErrorKind::WouldBlock);
        let second = cache.take_paired(q, h(20), 8, || Ok(())).unwrap().unwrap();
        assert_eq!(second.removed, first.removed);
        assert_eq!(second.added, first.added);
        assert!(cache.paired.is_none());
    }

    #[test]
    fn gc2_reader_never_detaches_past_the_retention_root_or_accepts_a_cycle() {
        let q = Query { from: h(4), retention: Some(h(3)), limit: None };
        for (to, expected) in [(h(22), "retention"), (h(5), "strict DAG")] {
            let mut delta = Delta::new(q.from, to).unwrap();
            let mut left = 10;
            let err = delta.advance(q, to, &mut left, ancestor, |id| {
                if id == h(5) { Ok(id) } else { parent(id) }
            }).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidData);
            assert!(err.to_string().contains(expected));
        }
    }
}
