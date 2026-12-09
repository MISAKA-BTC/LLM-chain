//! Detached G05 rewind, with per-turn work bounded by the adopted history cap.
//! Only an exact anchor R opening survives completion. These local cursors do
//! not alter WAL state, signatures, acceptance or maturity.
use super::*;
use super::palw_historical_state_v1::PalwHistoricalViewV1;
use crate::consensus::reader_store_io_error;
use kaspa_consensus_core::{
    palw_gc2::header::Gc2AcceptedAncestryV1,
    palw_native_resource_v1::{NativeChainStateV1, NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_state_v2::moe3_award::gc2_confirmation::{Gc2AnchorAwardOpeningV1, Gc2ConfirmationRequestV1},
};
use std::io;
type Key = (BlockHash, Hash64, BlockHash);
struct Entry<T> {
    value: T,
    used: u64,
    _ticket: Option<NativeDemandLeaseV1>,
}
struct Rewind {
    current: BlockHash,
    state: NativeChainStateV1,
}
#[derive(Default)]
pub(super) struct Gc2MaturityRewindsV1 {
    scope: Option<(Hash64, PalwHistoricalViewV1)>,
    tick: u64,
    active: BTreeMap<Key, Entry<Rewind>>,
    ready: BTreeMap<Key, Entry<Gc2AnchorAwardOpeningV1>>,
}
fn pending(why: impl std::fmt::Display) -> io::Error { io::Error::new(io::ErrorKind::WouldBlock, why.to_string()) }
fn invalid(why: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }
fn book<T>(rows: &mut BTreeMap<Key, Entry<T>>, maximum: usize) -> io::Result<Option<NativeDemandLeaseV1>> {
    if maximum == 0 { return Err(invalid("GC2 history has zero native workspace")); }
    if rows.len() >= maximum {
        let old = *rows.iter().min_by_key(|(_, v)| v.used).expect("non-empty cache").0;
        rows.remove(&old);
    }
    reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Key, Entry<T>>() as u64).map_err(pending)
}

// Advance only complete steps. A failure leaves all earlier steps on the
// exact starting branch reusable and never advertises a partial result.
fn advance<T>(cursor: &mut T, target: BlockHash, budget: &mut u32,
    point: impl Fn(&T) -> BlockHash, mut previous: impl FnMut(&T) -> io::Result<T>,
) -> io::Result<bool> {
    while point(cursor) != target && *budget != 0 {
        *budget -= 1;
        *cursor = previous(cursor)?;
    }
    Ok(point(cursor) == target)
}

impl Gc2MaturityRewindsV1 {
    fn remember(&mut self, key: Key, maximum: usize, value: Gc2AnchorAwardOpeningV1) -> io::Result<Gc2AnchorAwardOpeningV1> {
        let lease = book(&mut self.ready, maximum)?;
        if let Some(owner) = &lease { owner.materialized_v1(); }
        self.ready.insert(key, Entry { value: value.clone(), used: self.tick, _ticket: lease });
        Ok(value)
    }
}

fn revert_one(
    current: &Rewind, parent: BlockHash, root: Hash64,
    delta: &kaspa_consensus_core::palw_state_v2::PalwStateDeltaV2,
    params: &kaspa_consensus_core::palw_state_v2::PalwStateParamsV2,
) -> io::Result<Rewind> {
    if parent == current.current || delta.point.block != current.current || root != current.state.state_root() {
        return Err(invalid("GC2 rewind delta does not open its actual accepted block"));
    }
    let state = current.state.try_delta_v1(delta, params, true).map_err(|e| {
        super::palw_historical_state_v1::walk_error(crate::processes::palw_state_walk::PalwStateWalkError::from(e))
    })?;
    if state.last_point().map(|p| p.block) != Some(parent) {
        return Err(invalid("GC2 monetary delta reverts to a different SecurityParent"));
    }
    Ok(Rewind { current: parent, state })
}

impl VirtualStateProcessor {
    pub(super) fn gc2_maturity_anchor_opening_v1(
        &self, request: &Gc2ConfirmationRequestV1<'_>, path: &Gc2AcceptedAncestryV1,
        parent: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, budget: &mut u32,
    ) -> io::Result<Gc2AnchorAwardOpeningV1> {
        let tip = path.tip();
        let anchor = path.anchor().block();
        if tip != request.selected_parent() || parent.last_point().map(|p| p.block) != Some(tip)
            || path.child().parent() != anchor || self.gc2_palw_inner_root_checked_v1(tip)? != parent.state_root() {
            return Err(invalid("GC2 rewind differs from the actual accepted parent state"));
        }
        let view = self.palw_historical_view_checked_v1()?;
        let scope = (request.profile(), view);
        let mut cache = self.gc2_maturity_rewinds.lock();
        if cache.scope != Some(scope) {
            *cache = Gc2MaturityRewindsV1 { scope: Some(scope), ..Default::default() };
        }
        cache.tick = cache.tick.saturating_add(1);
        let tick = cache.tick;
        let done_key = (request.claim(), path.child().parent_palw_commitment(), anchor);
        if let Some(row) = cache.ready.get_mut(&done_key) {
            row.used = tick;
            self.check_palw_historical_view_v1(&view)?;
            return Ok(row.value.clone());
        }
        let key = (tip, parent.state_root(), anchor);
        let limits = request.manifest().history;
        let maximum = (request.manifest().certification.max_observed_certificates as usize)
            .saturating_add(limits.max_parent_reads as usize);
        if !cache.active.contains_key(&key) {
            // Preserve the existing exact tip, short journal and pruning
            // snapshot paths. A first bounded attempt uses this turn's I/O;
            // an older target continues from the verified candidate parent.
            if *budget != limits.max_parent_reads {
                let _ = self.gc2_resolve_sender.try_send(VirtualStateProcessingMessage::ReevaluateGc2);
                return Err(pending("GC2 monetary anchor starts in its next full history slice"));
            }
            *budget = 0;
            match self.palw_historical_parent_checked_v1(&path.child()) {
                Ok(owner) => {
                    let opening = request.open_anchor_award(path, &owner.state_owner(), &self.native_redemption_params_v33)?;
                    self.check_palw_historical_state_v1(&owner)?;
                    self.check_palw_historical_view_v1(&view)?;
                    return cache.remember(done_key, maximum, opening);
                }
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::NotFound) => {}
                Err(error) => return Err(error),
            }
            let lease = book(&mut cache.active, limits.max_parent_reads as usize)?;
            let start = Rewind { current: tip, state: NativeChainStateV1::try_from_clone_v1(parent).map_err(pending)? };
            if let Some(owner) = &lease { owner.materialized_v1(); }
            cache.active.insert(key, Entry { value: start, used: tick, _ticket: lease });
        }
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("GC2 rewind needs native PALW parameters"))?;
        let store = self.palw_state_v2_store.try_read().ok_or_else(|| pending("GC2 delta store is changing"))?.clone();
        let row = cache.active.get_mut(&key).expect("initialized");
        row.used = tick;
        let complete = advance(&mut row.value, anchor, budget, |r| r.current, |r| {
            self.check_shutdown_boundary().map_err(pending)?;
            let link = self.gc2_accepted_link_inner_checked_v1(r.current)?;
            let (root, delta) = store.delta_of_retained_v1(r.current).map_err(reader_store_io_error)?;
            if link.profile() != scope.0 || link.block() != r.current {
                return Err(invalid("GC2 rewind link belongs to another profile or branch"));
            }
            let next = revert_one(r, link.parent(), root, &delta, params)?;
            if self.palw_committed_root_v1(&next.state) != link.parent_palw_commitment() {
                return Err(invalid("GC2 rewind does not reproduce the accepted SecurityParent root"));
            }
            Ok(next)
        })?;
        self.check_palw_historical_view_v1(&view)?;
        if !complete {
            let _ = self.gc2_resolve_sender.try_send(VirtualStateProcessingMessage::ReevaluateGc2);
            return Err(pending("GC2 monetary anchor rewind continues in its next bounded slice"));
        }
        let header = self.headers_store.get_header(anchor).map_err(reader_store_io_error)?;
        if row.value.state.last_point().map(|p| (p.block, p.daa_score, p.blue_score))
            != Some((anchor, header.daa_score, header.blue_score)) {
            return Err(invalid("GC2 monetary anchor clock differs from accepted header"));
        }
        let opening = request.open_anchor_award(path, &row.value.state, &self.native_redemption_params_v33)?;
        self.check_palw_historical_view_v1(&view)?;
        cache.active.remove(&key);
        cache.remember(done_key, maximum, opening)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gc2_maturity_rewinds_persisted_native_roots_and_rejects_a_different_parent() {
        use crate::model::stores::palw_state_v2::DbPalwStateV2Store;
        use kaspa_consensus_core::palw_state_v2::{
            apply_palw_transition_v3, PalwBlockContextV2, PalwBlockWorkV3, PalwChainStateV2, PalwStateParamsV2,
        };
        use kaspa_database::{create_temp_db, prelude::{CachePolicy, ConnBuilder}};
        use rocksdb::WriteBatch;
        let h = Hash64::from_u64_word;
        let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let mut store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(8));
        store.reindex_if_stale().unwrap();
        let params = PalwStateParamsV2::new(100,10,10,20,500,1000,h(1),4,1000,100,800,0).unwrap();
        let mut state = PalwChainStateV2::genesis();
        let mut roots = BTreeMap::new();
        for n in 1..=5 {
            let point = PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 };
            let (child, delta) = apply_palw_transition_v3(&state, &params, &point, &[], PalwBlockWorkV3::None).unwrap();
            let mut batch = WriteBatch::default();
            store.insert_delta_batch(&mut batch, point.block, child.state_root(), &delta).unwrap();
            db.write(batch).unwrap();
            roots.insert(point.block, child.state_root());
            state = child;
        }
        let target = h(1);
        let mut cursor = Rewind { current: h(5), state: NativeChainStateV1::try_from_clone_v1(&state).unwrap() };
        let (tip_root, tip_delta) = store.delta_of_retained_v1(h(5)).unwrap();
        assert!(revert_one(&cursor, h(2), tip_root, &tip_delta, &params).is_err());
        assert_eq!(cursor.state.state_root(), roots[&h(5)]);
        for n in (2..=5).rev() {
            let done = advance(&mut cursor, target, &mut 1, |r| r.current, |r| {
                let (root, delta) = store.delta_of_retained_v1(r.current).map_err(reader_store_io_error)?;
                revert_one(r, h(n-1), root, &delta, &params)
            }).unwrap();
            assert_eq!(done, n == 2);
            assert_eq!(cursor.current, h(n-1));
            assert_eq!(cursor.state.state_root(), roots[&cursor.current]);
        }
    }

    #[test]
    fn gc2_maturity_rewinds_across_slices_and_keeps_the_last_verified_point_on_failure() {
        let h = Hash64::from_u64_word;
        let mut state = (h(6), 6u64);
        let target = h(1);
        let step = |s: &(BlockHash, u64)| Ok((h(s.1-1), s.1-1));
        let point = |s: &(BlockHash, u64)| s.0;
        let mut two = 2;
        assert!(!advance(&mut state, target, &mut two, point, step).unwrap());
        assert_eq!((state.0, two), (h(4), 0));
        assert!(advance(&mut state, target, &mut 2, point, |_| Err(pending("temporarily absent delta"))).is_err());
        assert_eq!(state, (h(4), 4));
        assert!(!advance(&mut state, target, &mut 2, point, step).unwrap());
        assert!(advance(&mut state, target, &mut 1, point, step).unwrap());
        assert_eq!(state, (h(1), 1));
    }
}
