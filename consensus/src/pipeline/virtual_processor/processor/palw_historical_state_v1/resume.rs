//! One accepted parent per step, including each split and replay read.
//! A detached cursor never asserts that its source or target is selected.
//! Readers separately check selection and the accepting child's commitment.
use super::super::gc2_history_checked_v1::{check_history_header_v1, reachability_error};
use super::*;
use kaspa_consensus_core::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};
use kaspa_consensus_core::palw_state_v2::{PalwStateDeltaV2, PalwStateParamsV2};
use kaspa_database::prelude::StoreError;

#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub(super) parent: BlockHash,
    commitment: Option<Hash64>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Span {
    high: BlockHash,
    edges: u64,
}

struct Cursor {
    // The owner always stands at left, including during the search for
    // the join. No detached step is observable as a completed result.
    left: BlockHash,
    right: BlockHash,
    target: BlockHash,
    distance: u64,
    // Same balanced split as archived replay. 64 halvings suffice for
    // u64::MAX. Only the high endpoints of deferred halves are kept.
    stack: [Span; 65],
    depth: usize,
    seek: Option<Span>,
}

impl Cursor {
    fn new(from: BlockHash, target: BlockHash) -> Self {
        Self { left: from, right: target, target, distance: 0, stack: [Span { high: target, edges: 0 }; 65], depth: 0, seek: None }
    }

    // A failed retry at the very same edge must not renew a stalled
    // owner's reservation indefinitely. Include midpoint search progress.
    fn position(&self) -> (BlockHash, BlockHash, u64, usize, Option<Span>) {
        (self.left, self.right, self.distance, self.depth, self.seek)
    }

    fn complete(&self) -> bool {
        self.left == self.target && self.distance == 0 && self.depth == 0
    }

    fn advance(
        &mut self,
        limit: u64,
        mut ancestor: impl FnMut(BlockHash, BlockHash) -> io::Result<bool>,
        mut read: impl FnMut(BlockHash) -> io::Result<Edge>,
        mut fold: impl FnMut(BlockHash, Edge, bool) -> io::Result<()>,
    ) -> io::Result<bool> {
        for _ in 0..limit {
            if self.complete() {
                break;
            }
            let ascend = self.depth == 0 && ancestor(self.left, self.right)?;
            let mut edge = |child| {
                let e = read(child)?;
                if child == e.parent || e.parent == BlockHash::default() || !ancestor(e.parent, child)? {
                    return Err(invalid("historical parent is not a strict DAG ancestor"));
                }
                Ok(e)
            };
            if self.depth == 0 {
                // A semantic ancestor must be a DAG ancestor. Use this only
                // to choose the side that cannot be the join, never to infer
                // a semantic edge, distance, selection or acceptance.
                if ascend {
                    let e = edge(self.right)?;
                    if e.parent == self.left && self.distance == 0 {
                        fold(self.right, e, false)?;
                        self.left = self.right;
                        continue;
                    }
                    self.distance = self.distance.checked_add(1).ok_or_else(|| invalid("historical length overflow"))?;
                    self.right = e.parent;
                } else {
                    let e = edge(self.left)?;
                    fold(self.left, e, true)?;
                    self.left = e.parent;
                }
                if self.left == self.right && self.distance != 0 {
                    self.stack[0] = Span { high: self.target, edges: self.distance };
                    self.depth = 1;
                }
                continue;
            }

            let span = self.stack[self.depth - 1];
            if span.edges == 1 {
                let e = edge(span.high)?;
                if e.parent != self.left {
                    return Err(invalid("historical redo changed its join"));
                }
                fold(span.high, e, false)?;
                self.left = span.high;
                self.distance -= 1;
                self.depth -= 1;
                continue;
            }

            let right = span.edges / 2;
            let mut seek = self.seek.unwrap_or(Span { high: span.high, edges: right });
            seek.high = edge(seek.high)?.parent;
            seek.edges -= 1;
            if seek.edges > 0 {
                self.seek = Some(seek);
            } else {
                self.seek = None;
                self.stack[self.depth - 1].edges = right;
                self.stack[self.depth] = Span { high: seek.high, edges: span.edges - right };
                self.depth += 1;
            }
        }
        Ok(self.complete())
    }
}

type Point = (BlockHash, Hash64);
#[derive(Clone, Copy, Eq, PartialEq)]
enum Source {
    Tip(Point),
    Snapshot(Point),
}
impl Source {
    fn point(self) -> Point {
        match self {
            Self::Tip(point) | Self::Snapshot(point) => point,
        }
    }
}

struct Replay {
    key: HistoricalStateKeyV1,
    profile: Option<Hash64>,
    source: Source,
    cursor: Cursor,
    state: Arc<NativeChainStateV1>,
    waiting: bool,
    stalled: bool,
    used: std::time::Instant,
    _lease: Option<NativeDemandLeaseV1>,
}

type Slots = [Option<Box<Replay>>; 4];
const IDLE_SECONDS: u64 = 300;

// Four independent queries can make progress. Keep no hash-indexed,
// history-sized path. The row is charged before boxing and the state owns
// its own typed reservation, including while another reader borrows it.
#[derive(Default)]
pub(in super::super) struct HistoricalReplaysV1 {
    rows: parking_lot::Mutex<Slots>,
    pub(super) cold: parking_lot::Mutex<Option<super::falcon::ColdCursor>>,
    pub(in super::super) paid: super::super::gc2_certificate_relay_v1::PaidSearches,
}

impl HistoricalReplaysV1 {
    pub(in super::super) fn expire(&self) {
        self.paid.expire();
        if let Some(mut rows) = self.rows.try_lock() {
            expire_slots(&mut rows, std::time::Instant::now());
        }
    }

    /// Local work only. A completed cursor can still await activation
    /// history, the original commitment or the caller's selection check.
    pub(in super::super) fn status(&self) -> Option<serde_json::Value> {
        let rows = self.rows.try_lock()?;
        let count = |test: fn(&Replay) -> bool| rows.iter().flatten().filter(|row| test(row)).count();
        Some(serde_json::json!({
            "slots": rows.len(),
            "inProgress": count(|row| !row.cursor.complete()),
            "waitingForRow": count(|row| row.waiting),
            "stalled": count(|row| row.stalled),
            "atTarget": count(|row| row.cursor.complete()),
            "snapshotSources": count(|row| matches!(row.source, Source::Snapshot(_))),
            "idleExpirySeconds": IDLE_SECONDS,
        }))
    }
}

fn same_request(old: HistoricalStateKeyV1, new: HistoricalStateKeyV1) -> bool {
    old.view == new.view && old.pruning_snapshot == new.pruning_snapshot && old.target == new.target && old.root == new.root
}

fn closer_snapshot(tip: Option<u64>, snapshot: Option<u64>, target: u64) -> bool {
    snapshot.map_or(u64::MAX, |s| s.abs_diff(target)) < tip.map_or(u64::MAX, |s| s.abs_diff(target))
}

fn capacity(error: &Error) -> bool {
    Wait::classify(error) == Some(Wait::Memory)
}

fn expire_slots(rows: &mut Slots, now: std::time::Instant) {
    for slot in rows {
        if slot.as_ref().is_some_and(|row| now.saturating_duration_since(row.used).as_secs() >= IDLE_SECONDS) {
            *slot = None;
        }
    }
}

// Reinvestment observations rotate *before* reopening the spent origin.
// Plain LRU would erase every cursor just before its next slice with five
// long origins. Defer admission instead. A missing edge can still switch
// sources within its own slot when there is no room to retain both.
fn replay_slot(rows: &Slots, key: HistoricalStateKeyV1, source: Source) -> io::Result<(usize, bool)> {
    if let Some(index) = rows.iter().position(|r| r.as_ref().is_some_and(|r| r.source == source && same_request(r.key, key))) {
        return Ok((index, true));
    }
    rows.iter()
        .position(Option::is_none)
        .or_else(|| rows.iter().rposition(|r| r.as_ref().is_some_and(|r| r.cursor.complete())))
        .or_else(|| rows.iter().rposition(|r| r.as_ref().is_some_and(|r| r.waiting && same_request(r.key, key))))
        // Four repeatedly missing origins must not monopolize admission
        // even when they are queried immediately after each idle expiry.
        .or_else(|| rows.iter().rposition(|r| r.as_ref().is_some_and(|r| r.stalled)))
        .map(|index| (index, false))
        .ok_or_else(|| Wait::Memory.error("detached history workspace occupied"))
}

// The caller has taken its own row. Prefer the completed owner, then a
// blocked alternate. A newcomer denied a reservation must not evict a
// productive reader on every retry. An existing reader can free one more
// owner to make room for its transactional fold.
fn release_for_capacity(rows: &mut Slots, resuming: bool) {
    let victim = rows
        .iter()
        .rposition(|r| r.as_ref().is_some_and(|r| r.cursor.complete()))
        .or_else(|| rows.iter().rposition(|r| r.as_ref().is_some_and(|r| r.waiting || r.stalled)))
        .or_else(|| if resuming { rows.iter().rposition(Option::is_some) } else { None });
    if let Some(index) = victim {
        rows[index] = None;
    }
}

fn missing(error: &Error) -> bool {
    error.kind() == ErrorKind::NotFound || error.get_ref().is_some_and(|cause| {
        cause.is::<MissingHistory>()
            || matches!(cause.downcast_ref::<StoreError>(), Some(StoreError::KeyNotFound(_)))
            || matches!(cause.downcast_ref::<PalwStateWalkError>(), Some(PalwStateWalkError::MissingDelta(_)))
    })
}

// Opening an anchor consumes no parent reads. If an alternate itself
// disappeared, a previously blocked owner must still get a turn to observe
// a restored row. Never retry a fold, corruption or reservation failure here.
fn open_anchor<T>(
    preferred: Source,
    fallback: Option<Source>,
    mut load: impl FnMut(Source) -> io::Result<T>,
) -> io::Result<T> {
    match load(preferred) {
        Err(error) if missing(&error) => match fallback.filter(|s| *s != preferred) {
            Some(other) => load(other),
            None => Err(error),
        },
        result => result,
    }
}

fn fold_checked(
    input: &NativeChainStateV1,
    (child, edge, undo): (BlockHash, Edge, bool),
    (root, delta): (Hash64, &PalwStateDeltaV2),
    params: &PalwStateParamsV2,
    genesis: BlockHash,
    committed_root: impl FnOnce(&NativeChainStateV1) -> Hash64,
) -> io::Result<NativeChainStateV1> {
    let (before, after) = if undo { (child, edge.parent) } else { (edge.parent, child) };
    let at = |state: &NativeChainStateV1| state.last_point().map_or(genesis, |p| p.block);
    if at(input) != before {
        return Err(invalid("historical owner starts on another branch"));
    }
    if delta.point.block != child {
        return Err(invalid("historical delta names a different child"));
    }
    // A failed reservation or a missing context leaves the predecessor
    // and its cursor unmodified. Only install a fully checked result.
    let output = input.try_delta_v1(delta, params, undo).map_err(|err| walk_error(err.into()))?;
    let (parent_state, child_state) = if undo { (&output, input) } else { (input, &output) };
    if at(&output) != after
        || child_state.state_root() != root
        || edge.commitment.is_some_and(|expected| committed_root(parent_state) != expected)
    {
        return Err(invalid("historical delta, retained child root or accepted parent commitment differs"));
    }
    Ok(output)
}

impl VirtualStateProcessor {
    pub(super) fn historical_edge_v1(&self, child: BlockHash) -> io::Result<Edge> {
        if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
            return Err(ErrorKind::Interrupted.into());
        }
        if child == self.genesis.hash {
            return Err(invalid("historical traversal passed genesis"));
        }
        let header = self.headers_store.get_header(child).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, child)?;
        if self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score).is_some() {
            let link = self.gc2_accepted_link_inner_checked_v1(child)?;
            return Ok(Edge { parent: link.parent(), commitment: Some(link.parent_palw_commitment()) });
        }
        Ok(Edge { parent: self.gc2_security_parent_inner_checked_v1(child)?, commitment: None })
    }

    pub(super) fn historical_fold_v1(
        &self,
        store: &DbPalwStateV2Store,
        input: &NativeChainStateV1,
        child: BlockHash,
        edge: Edge,
        undo: bool,
    ) -> io::Result<NativeChainStateV1> {
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("missing historical PALW parameters"))?;
        let (root, delta) = store.delta_of_retained_v1(child).map_err(|err| match err {
            StoreError::KeyNotFound(_) => walk_error(PalwStateWalkError::MissingDelta(child)),
            other => reader_store_io_error(other),
        })?;
        let output = fold_checked(input, (child, edge, undo), (root, &delta), params, self.genesis.hash, |parent| {
            self.palw_committed_root_v1(parent)
        })?;
        self.check_falcon_edge_v1(if undo { &output } else { input }, edge.parent, &delta)?;
        Ok(output)
    }

    fn historical_source_v1(&self, key: HistoricalStateKeyV1) -> io::Result<Source> {
        match (key.tip, key.pruning_snapshot) {
            (None, None) => Err(missing_history_v1("historical state has no materialized anchor")),
            (Some(tip), None) => Ok(Source::Tip(tip)),
            (None, Some(snapshot)) => Ok(Source::Snapshot(snapshot)),
            (Some(tip), Some(snapshot)) => {
                if tip.0 == key.target {
                    return Ok(Source::Tip(tip));
                }
                if snapshot.0 == key.target {
                    return Ok(Source::Snapshot(snapshot));
                }
                // Only a scheduling hint. Scores never determine the join or
                // replace the authenticated parent reads of either branch.
                let score = |block| -> io::Result<Option<u64>> {
                    let Some(header) = self.headers_store.get_header(block).optional().map_err(reader_store_io_error)? else {
                        return Ok(None);
                    };
                    check_history_header_v1(&header, block)?;
                    Ok(Some(header.blue_score))
                };
                let target = score(key.target)?.ok_or_else(|| missing_history_v1("missing historical target header"))?;
                Ok(if closer_snapshot(score(tip.0)?, score(snapshot.0)?, target) {
                    Source::Snapshot(snapshot)
                } else {
                    Source::Tip(tip)
                })
            }
        }
    }

    fn historical_owner_v1(&self, store: &DbPalwStateV2Store, source: Source) -> io::Result<Arc<NativeChainStateV1>> {
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("missing historical PALW parameters"))?;
        let (at, state) = match source {
            Source::Tip(_) => store.load_tip_cached(params).map_err(reader_store_io_error)?,
            Source::Snapshot(_) => store
                .load_pruning_snapshot_retained_v1(params)
                .map_err(reader_store_io_error)?
                .map(|(at, state)| (at, Arc::new(state))),
        }
        .ok_or_else(|| missing_history_v1("historical source disappeared"))?;
        if at != source.point().0 {
            return Err(pending(HistoryGenerationChanged));
        }
        if state.state_root() != source.point().1 {
            return Err(invalid("materialized source root differs from its retained key"));
        }
        Ok(state)
    }

    pub(super) fn palw_historical_slice_v1(
        &self,
        store: &DbPalwStateV2Store,
        key: HistoricalStateKeyV1,
    ) -> io::Result<Arc<NativeChainStateV1>> {
        let profile = self.native_redemption_params_v33.isolated_gc2_profile();
        let id = profile.map(|p| p.id());
        let limit = match profile {
            Some(profile) => u64::from(profile.manifest().history.max_parent_reads),
            None => self
                .native_redemption_params_v33
                .pruning_depth()
                .checked_mul(2)
                .and_then(|n| n.checked_add(2))
                .ok_or_else(|| pending("legacy history budget overflow"))?,
        };
        if limit == 0 {
            return Err(invalid("zero historical parent read budget"));
        }
        if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
            if let Some(mut rows) = self.palw_history_replays.rows.try_lock() {
                *rows = Default::default();
            }
            return Err(ErrorKind::Interrupted.into());
        }
        let exact = key.tip.filter(|tip| tip.0 == key.target).map(Source::Tip)
            .or_else(|| key.pruning_snapshot.filter(|p| p.0 == key.target && Some(p.1) == key.root).map(Source::Snapshot));
        if let Some(source) = exact {
            match self.historical_owner_v1(store, source) {
                Err(e) if missing(&e) => {} // A different retained anchor may still reach the target.
                result => return result,
            }
        }
        self.palw_history_replays.expire();
        let mut rows = self.palw_history_replays.rows.try_lock().ok_or_else(|| pending("historical replay workspace busy"))?;
        let ancestor = |low, high| self.reachability_service.try_is_dag_ancestor_of(low, high).map_err(reachability_error);
        for slot in rows.iter_mut() {
            let Some(row) = slot else {
                continue;
            };
            if row.profile != id
                || row.key.view != key.view
                || row.key.pruning_snapshot != key.pruning_snapshot
                || (row.key.target == key.target && row.key.root != key.root)
            {
                *slot = None;
                continue;
            }
            if same_request(row.key, key)
                && let Source::Tip((block, root)) = row.source
                && key.tip != Some((block, root))
            {
                // Never splice a moving tip into an in-flight replay. Reopen
                // the original root as an independent historical anchor.
                // DAG membership is only an eviction hint. No selected-chain
                // assertion transfers to the current tip or to this owner.
                if let Some((tip, _)) = key.tip
                    && tip != block
                    && store.state_root_of(block).optional().map_err(reader_store_io_error)? == Some(root)
                    && ancestor(block, tip).or_else(|error| if missing(&error) { Ok(false) } else { Err(error) })?
                    && self
                        .statuses_store
                        .try_read()
                        .ok_or_else(|| pending("historical anchor status changing"))?
                        .get(block)
                        .optional()
                        .map_err(reader_store_io_error)?
                        == Some(StatusUTXOValid)
                {
                    continue;
                }
                *slot = None;
            }
        }
        // Alternate only when an actual row is missing. A failed reservation
        // must retry the same step. In particular a one-read turn that found
        // a gap cannot spend a second parent read on the other anchor.
        let previous = rows.iter().flatten().find(|r| same_request(r.key, key));
        let source = match previous {
            None => self.historical_source_v1(key)?,
            Some(row) if !row.waiting => row.source,
            Some(row) => match row.source {
                Source::Tip(_) => key.pruning_snapshot.map(Source::Snapshot),
                Source::Snapshot(_) => rows
                    .iter()
                    .flatten()
                    .find(|r| same_request(r.key, key) && matches!(r.source, Source::Tip(_)))
                    .map(|r| r.source)
                    .or_else(|| key.tip.map(Source::Tip)),
            }
            .unwrap_or(row.source),
        };
        let previous = previous.map(|r| r.source);
        let fallback = previous.or_else(|| match source {
            Source::Tip(_) => key.pruning_snapshot.map(Source::Snapshot),
            Source::Snapshot(_) => key.tip.map(Source::Tip),
        });
        let (index, resuming, mut row) = open_anchor(source, fallback, |source| {
            let (index, resuming) = replay_slot(&rows, key, source)?;
            if resuming {
                return Ok((index, true, rows[index].take().expect("matched historical owner")));
            }
            // Keep the previous owner intact until a replacement opens.
            if rows[index].as_ref().is_some_and(|old| old.cursor.complete()) {
                rows[index] = None;
            }
            let lease = reserve_native_pending_requests_v1(std::mem::size_of::<Replay>() as u64).map_err(availability::native)?;
            let state = self.historical_owner_v1(store, source)?;
            rows[index] = None;
            let row = Box::new(Replay {
                key,
                profile: id,
                source,
                cursor: Cursor::new(source.point().0, key.target),
                state,
                waiting: false,
                stalled: false,
                used: std::time::Instant::now(),
                _lease: lease,
            });
            if let Some(owner) = &row._lease {
                owner.materialized_v1();
            }
            Ok((index, false, row))
        }).inspect_err(|err| {
            if capacity(err) {
                release_for_capacity(&mut rows, false);
            }
        })?;
        let switching = previous.is_some_and(|s| s != row.source);
        let Replay { cursor, state, .. } = &mut *row;
        let before = cursor.position();
        let result = cursor.advance(
            limit,
            ancestor,
            |child| {
                // A served snapshot need not retain its own undo record.
                // Never walk below that boundary hoping to find an older
                // join. An archived node can still use its actual journal.
                if child == key.view.pruning_point && store.state_root_of(child).optional().map_err(reader_store_io_error)?.is_none() {
                    return Err(walk_error(PalwStateWalkError::MissingDelta(child)));
                }
                self.historical_edge_v1(child)
            },
            |child, edge, undo| {
                *state = Arc::new(self.historical_fold_v1(store, state, child, edge, undo)?);
                Ok(())
            },
        );
        let advanced = cursor.position() != before;
        // Keep the cursor on a transient metadata-lock conflict. A changed
        // generation discards it before any subsequent step.
        let result = match self.check_palw_historical_view_v1(&key.view) {
            Err(error) if error.get_ref().is_some_and(|e| e.is::<HistoryGenerationChanged>())
                || result.as_ref().is_err_and(|e| matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::InvalidData)) => return Err(error),
            Err(error) => Err(error),
            Ok(()) => result,
        };
        let result = match result {
            Err(e) if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound) && Wait::classify(&e).is_none() => {
                return Err(e);
            }
            Err(e) => {
                row.waiting = missing(&e);
                // First refusal gets a retry (or an alternate source).
                // Repeated zero-progress retries and gaps at both sources
                // may yield this slot to a different allocation.
                row.stalled = (resuming && !advanced) || (switching && (!advanced || row.waiting));
                if capacity(&e) {
                    release_for_capacity(&mut rows, resuming);
                    // No verified work yet. Give back this new owner's
                    // ticket instead of starving an existing fold.
                    if !resuming && !advanced {
                        return Err(e);
                    }
                }
                Err(e)
            }
            Ok(done) => {
                row.waiting = false;
                row.stalled = false;
                Ok(done)
            }
        };
        let output = Arc::clone(&row.state);
        if row.cursor.complete() {
            // Only the last completed owner is useful to the immediate
            // activation retry / inventory-to-frame handoff. Release other
            // completed owners and any competing source for this target.
            for slot in rows.iter_mut() {
                if slot.as_ref().is_some_and(|other| other.cursor.complete() || same_request(other.key, key)) {
                    *slot = None;
                }
            }
        }
        if advanced || row.cursor.complete() {
            row.used = std::time::Instant::now();
        }
        rows[..=index].rotate_right(1);
        rows[0] = Some(row);
        drop(rows);
        if !result? {
            self.request_gc2_resolution();
            return Err(pending(super::super::gc2_history_checked_v1::HistoricalPathTooLong));
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> BlockHash {
        Hash64::from_u64_word(n)
    }
    fn number(id: BlockHash) -> u64 {
        id.to_le_u64()[7]
    }
    fn edge(parent: u64) -> Edge {
        Edge { parent: h(parent), commitment: None }
    }
    fn earlier(low: BlockHash, high: BlockHash) -> io::Result<bool> {
        Ok(number(low) <= number(high))
    }
    fn previous(child: BlockHash) -> io::Result<Edge> {
        Ok(edge(number(child) - 1))
    }

    #[test]
    fn detached_missing_alternate_reopens_restored_origin_without_retrying_capacity_or_corruption() {
        let tip = Source::Tip((h(6), h(60)));
        let snapshot = Source::Snapshot((h(1), h(10)));
        for (first, other) in [(tip, snapshot), (snapshot, tip)] {
            let mut opens = 0;
            let restored = open_anchor(first, Some(other), |source| {
                opens += 1;
                if source == first { Err(missing_history_v1("anchor unavailable")) } else { Ok(source.point()) }
            }).unwrap();
            assert_eq!(restored, other.point());
            assert_eq!(opens, 2);
            for error in [Wait::Memory.error("full"), invalid("root"), pending(HistoryGenerationChanged)] {
                let mut refusal = Some(error);
                assert!(open_anchor(first, Some(other), |_| Err::<(), _>(refusal.take().unwrap())).is_err());
            }
            let mut calls = 0;
            assert!(open_anchor(first, Some(other), |_| {
                calls += 1;
                Err::<(), _>(missing_history_v1("both absent"))
            }).is_err());
            assert_eq!(calls, 2);
        }
    }

    #[test]
    fn detached_rewind_preserves_the_read_limit_at_and_across_slice_boundaries() {
        for limit in [1, 8, 32] {
            for distance in [0, 1, limit - 1, limit, limit + 1, 6 * limit + 1] {
                let mut cursor = Cursor::new(h(distance + 1), h(1));
                let mut at = distance + 1;
                let mut calls = 0u64;
                loop {
                    let mut reads = 0;
                    let done = cursor
                        .advance(
                            limit,
                            earlier,
                            |child| {
                                reads += 1;
                                previous(child)
                            },
                            |child, p, undo| {
                                assert!(undo);
                                assert_eq!((child, p.parent), (h(at), h(at - 1)));
                                at -= 1;
                                Ok(())
                            },
                        )
                        .unwrap();
                    calls += 1;
                    assert!(reads <= limit);
                    assert_eq!(done, at == 1);
                    if done {
                        break;
                    }
                    assert_eq!(reads, limit);
                }
                assert_eq!(calls, distance.div_ceil(limit).max(1));
            }
        }
    }

    #[test]
    fn detached_snapshot_near_target_uses_one_read_and_never_walks_below_the_join() {
        let absent = missing_history_v1("missing accepted link");
        assert!(missing(&absent));
        assert!(!missing(&pending(absent.to_string())));
        assert!(!missing(&invalid(absent.to_string())));
        assert!(closer_snapshot(Some(50_000), Some(10), 11));
        assert!(!closer_snapshot(Some(50_000), Some(10), 49_999));
        let mut cursor = Cursor::new(h(10), h(11));
        assert!(
            cursor
                .advance(
                    1,
                    earlier,
                    |child| {
                        assert_eq!(child, h(11));
                        Ok(edge(10))
                    },
                    |child, p, undo| {
                        assert_eq!((child, p.parent, undo), (h(11), h(10), false));
                        Ok(())
                    }
                )
                .unwrap()
        );
    }

    #[test]
    fn detached_replay_retries_exact_split_and_failed_fold_once_without_publishing_prefix() {
        let mut cursor = Cursor::new(h(1), h(4097));
        let mut next = 2;
        let mut gap = true;
        let mut refused = true;
        let mut reads = 0;
        for _ in 0..100_000 {
            let result = cursor.advance(
                1,
                earlier,
                |child| {
                    reads += 1;
                    if reads == 5000 {
                        gap = false;
                        return Err(walk_error(PalwStateWalkError::MissingDelta(child)));
                    }
                    if reads == 5001 {
                        assert_eq!(child, h(4097 - (5000 - 4097)));
                    }
                    previous(child)
                },
                |child, _, undo| {
                    assert!(!undo);
                    assert_eq!(child, h(next));
                    if next == 321 && refused {
                        refused = false;
                        return Err(reader_store_io_error(StoreError::LocalResourceUnavailable("native ticket".into())));
                    }
                    next += 1;
                    Ok(())
                },
            );
            match result {
                Ok(true) => break,
                Ok(false) => assert!(!cursor.complete()),
                Err(err) => {
                    assert_eq!(err.kind(), ErrorKind::WouldBlock);
                    assert_ne!(capacity(&err), missing(&err));
                    assert!(!cursor.complete());
                }
            }
        }
        assert!(cursor.complete() && !gap && !refused);
        assert_eq!(next, 4098);
        assert!(reads < 16 * 4097);
    }

    #[test]
    fn detached_fork_orders_undo_and_redo_even_when_a_raw_parent_is_not_selected() {
        let mut cursor = Cursor::new(h(7), h(9));
        let mut steps = Vec::new();
        // 7 is in the DAG past of 9, but not on its accepted chain.
        let dag = |low, high| Ok(number(low) <= 2 || matches!((number(low), number(high)), (7, 9) | (8, 9) | (6, 7)));
        for _ in 0..20 {
            if cursor
                .advance(
                    1,
                    dag,
                    |child| {
                        Ok(edge(match number(child) {
                            9 => 8,
                            8 => 2,
                            7 => 6,
                            6 => 2,
                            _ => panic!("read below the common ancestor"),
                        }))
                    },
                    |child, _, undo| {
                        steps.push((number(child), undo));
                        Ok(())
                    },
                )
                .unwrap()
            {
                break;
            }
        }
        assert!(cursor.complete());
        assert_eq!(steps, [(7, true), (6, true), (8, false), (9, false)]);
    }

    #[test]
    fn detached_replay_rejects_changed_redo_parent_and_zero_or_self_edges() {
        let mut cursor = Cursor::new(h(1), h(3));
        assert!(!cursor.advance(3, earlier, previous, |_, _, _| unreachable!()).unwrap());
        let err = cursor.advance(1, |_, _| Ok(true), |_| Ok(edge(4)), |_, _, _| unreachable!()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        for parent in [0, 5] {
            let mut cursor = Cursor::new(h(5), h(1));
            let err = cursor.advance(1, earlier, |_| Ok(edge(parent)), |_, _, _| unreachable!()).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidData);
        }
    }

    #[test]
    fn detached_replay_distinguishes_request_scope_from_a_moving_tip() {
        let key = HistoricalStateKeyV1 {
            view: PalwHistoricalViewV1 { epoch: 7, active: None, stable: true, utxos_started: false, utxos_imported: false, pruning_point: h(2) },
            target: h(10),
            root: Some(h(100)),
            tip: Some((h(18), h(180))),
            pruning_snapshot: Some((h(2), h(20))),
        };
        assert!(same_request(key, HistoricalStateKeyV1 { tip: Some((h(19), h(190))), ..key }));
        assert!(key.view.complete());
        for (utxos_started, utxos_imported) in [(true, false), (true, true), (false, true)] {
            let view = PalwHistoricalViewV1 { utxos_started, utxos_imported, ..key.view };
            assert!(!view.complete());
            assert!(!same_request(key, HistoricalStateKeyV1 { view, ..key }));
        }
        for changed in [
            HistoricalStateKeyV1 { target: h(11), ..key },
            HistoricalStateKeyV1 { root: Some(h(101)), ..key },
            HistoricalStateKeyV1 { pruning_snapshot: Some((h(2), h(21))), ..key },
            HistoricalStateKeyV1 { view: PalwHistoricalViewV1 { epoch: 8, ..key.view }, ..key },
            HistoricalStateKeyV1 { view: PalwHistoricalViewV1 { pruning_point: h(3), ..key.view }, ..key },
        ] {
            assert!(!same_request(key, changed));
        }
    }

    fn replay(target: u64) -> Box<Replay> {
        let key = HistoricalStateKeyV1 {
            view: PalwHistoricalViewV1 { epoch: 7, active: None, stable: true, utxos_started: false, utxos_imported: false, pruning_point: h(1) },
            target: h(target),
            root: Some(h(100 + target)),
            tip: Some((h(20), h(120))),
            pruning_snapshot: Some((h(1), h(101))),
        };
        let state = kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis();
        Box::new(Replay {
            key,
            profile: None,
            source: Source::Tip(key.tip.unwrap()),
            cursor: Cursor::new(h(20), key.target),
            state: Arc::new(NativeChainStateV1::try_from_clone_v1(&state).unwrap()),
            waiting: false,
            stalled: false,
            used: std::time::Instant::now(),
            _lease: None,
        })
    }

    #[test]
    fn detached_five_rotating_spent_origins_finish_without_restarting() {
        let mut slots: Slots = Default::default();
        let mut starts = [0; 5];
        let mut reads = [0; 5];
        let mut finished = [false; 5];
        let mut deferred = 0;
        for _ in 0..40 {
            for i in 0..finished.len() {
                if finished[i] {
                    continue;
                }
                let next = replay(i as u64 + 2);
                let (index, resuming) = match replay_slot(&slots, next.key, next.source) {
                    Ok(slot) => slot,
                    Err(error) => {
                        assert!(capacity(&error));
                        assert!(!missing(&error));
                        deferred += 1;
                        continue;
                    }
                };
                let mut row = if resuming {
                    slots[index].take().unwrap()
                } else {
                    starts[i] += 1;
                    next
                };
                finished[i] = row
                    .cursor
                    .advance(
                        1,
                        earlier,
                        |child| {
                            reads[i] += 1;
                            previous(child)
                        },
                        |_, _, _| Ok(()),
                    )
                    .unwrap();
                slots[..=index].rotate_right(1);
                slots[0] = Some(row);
            }
            if finished.iter().all(|done| *done) {
                break;
            }
        }
        assert!(deferred > 0);
        assert_eq!(finished, [true; 5]);
        assert_eq!(starts, [1; 5]);
        assert_eq!(reads, [18, 17, 16, 15, 14]);
    }

    #[test]
    fn detached_full_slots_reuse_own_missing_source_and_expire_stalled_owners() {
        let mut slots: Slots = std::array::from_fn(|i| Some(replay(i as u64 + 2)));
        let newcomer = replay(8);
        let stalled = slots[1].as_mut().unwrap();
        stalled.waiting = true;
        let key = stalled.key;
        let snapshot = Source::Snapshot(key.pruning_snapshot.unwrap());
        assert_eq!(replay_slot(&slots, key, snapshot).unwrap(), (1, false));
        assert!(replay_slot(&slots, newcomer.key, newcomer.source).is_err());
        for row in slots.iter_mut().flatten() {
            row.stalled = true;
        }
        assert_eq!(replay_slot(&slots, newcomer.key, newcomer.source).unwrap(), (3, false));
        assert_eq!(replay_slot(&slots, key, snapshot).unwrap(), (1, false));
        let row = slots[2].as_mut().unwrap();
        row.cursor = Cursor::new(row.key.target, row.key.target);
        assert_eq!(replay_slot(&slots, key, snapshot).unwrap(), (2, false));
        let now = std::time::Instant::now();
        for row in slots.iter_mut().flatten() {
            row.used = now + std::time::Duration::from_secs(u64::from(!row.waiting));
        }
        expire_slots(&mut slots, now + std::time::Duration::from_secs(IDLE_SECONDS));
        assert_eq!(replay_slot(&slots, newcomer.key, newcomer.source).unwrap(), (1, false));
        assert!(slots[1].is_none());
        assert_eq!(slots.iter().flatten().count(), 3);
    }

    #[test]
    fn detached_memory_pressure_releases_completed_then_blocked_before_productive_slots() {
        let mut slots: Slots = std::array::from_fn(|i| Some(replay(i as u64 + 2)));
        let row = slots[0].as_mut().unwrap();
        row.cursor = Cursor::new(row.key.target, row.key.target);
        slots[2].as_mut().unwrap().waiting = true;
        release_for_capacity(&mut slots, false);
        assert!(slots[0].is_none());
        release_for_capacity(&mut slots, false);
        assert!(slots[2].is_none());
        release_for_capacity(&mut slots, false);
        assert_eq!(slots.iter().flatten().count(), 2);
        release_for_capacity(&mut slots, true);
        assert!(slots[3].is_none());
        assert!(slots[1].is_some());
    }

    #[test]
    fn detached_native_fold_binds_child_delta_and_wrapped_parent_in_both_directions() {
        use kaspa_consensus_core::palw_state_v2::{PalwBlockContextV2, PalwBlockWorkV3, PalwChainStateV2, apply_palw_transition_v3};
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 800, 0).unwrap();
        let parent = PalwChainStateV2::genesis();
        let point = PalwBlockContextV2 { block: h(2), daa_score: 1, blue_score: 1, subsidy: 0 };
        let (child, delta) = apply_palw_transition_v3(&parent, &params, &point, &[], PalwBlockWorkV3::None).unwrap();
        let parent = NativeChainStateV1::try_from_clone_v1(&parent).unwrap();
        let child = NativeChainStateV1::try_from_clone_v1(&child).unwrap();
        let wrapped = h(88);
        let edge = Edge { parent: h(1), commitment: Some(wrapped) };
        let root = child.state_root();
        for (start, expected, undo) in [(&parent, root, false), (&child, parent.state_root(), true)] {
            let run = |block, edge, recorded| {
                fold_checked(start, (block, edge, undo), (recorded, &delta), &params, h(1), |state| {
                    assert_eq!(state.state_root(), parent.state_root());
                    wrapped
                })
            };
            let before = start.state_root();
            assert_eq!(run(h(2), edge, root).unwrap().state_root(), expected);
            for bad in [
                run(h(3), edge, root),
                run(h(2), edge, h(99)),
                run(h(2), Edge { parent: h(7), ..edge }, root),
                run(h(2), Edge { commitment: Some(h(77)), ..edge }, root),
            ] {
                assert_eq!(bad.err().unwrap().kind(), ErrorKind::InvalidData);
                assert_eq!(start.state_root(), before);
            }
        }
    }

    #[test]
    fn detached_every_parent_gap_matches_uninterrupted_small_forks() {
        // Separate an ascending depth from the child direction to build an
        // independent expected sequence, including zero-length suffixes.
        for left in 0..=5u64 {
            for right in 0..=5u64 {
                let id = |branch, depth| if depth == 0 { 1 } else { branch + depth };
                let start = id(10, left);
                let target = id(20, right);
                let expected =
                    (1..=left).rev().map(|d| (id(10, d), true)).chain((1..=right).map(|d| (id(20, d), false))).collect::<Vec<_>>();
                let ancestor = |low, high| {
                    let (a, b) = (number(low), number(high));
                    Ok(a == 1 || (a / 10 == b / 10 && a <= b))
                };
                let run = |fault: Option<usize>| {
                    let mut cursor = Cursor::new(h(start), h(target));
                    let mut steps = Vec::new();
                    let mut reads = Vec::new();
                    let mut failed = None;
                    for _ in 0..80 {
                        let result = cursor.advance(
                            1,
                            ancestor,
                            |child| {
                                let n = number(child);
                                assert_ne!(n, 1);
                                if fault == Some(reads.len()) && failed.is_none() {
                                    failed = Some(n);
                                    return Err(pending("missing parent"));
                                }
                                if fault == Some(reads.len()) {
                                    assert_eq!(failed, Some(n));
                                }
                                reads.push(n);
                                Ok(edge(id((n / 10) * 10, (n % 10) - 1)))
                            },
                            |child, _, undo| {
                                steps.push((number(child), undo));
                                Ok(())
                            },
                        );
                        match result {
                            Err(error) => assert_eq!(error.kind(), ErrorKind::WouldBlock),
                            Ok(true) => break,
                            Ok(false) => (),
                        }
                    }
                    assert!(cursor.complete());
                    assert_eq!(steps, expected);
                    reads
                };
                let baseline = run(None);
                for gap in 0..baseline.len() {
                    assert_eq!(run(Some(gap)), baseline);
                }
            }
        }
    }
}
