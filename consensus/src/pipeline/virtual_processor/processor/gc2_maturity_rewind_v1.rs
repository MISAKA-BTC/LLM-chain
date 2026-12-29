//! Detached G05 rewind, with per-turn work bounded by the adopted history cap.
//! Only an exact anchor R opening survives completion. These local cursors do
//! not alter WAL state, signatures, acceptance or maturity.
use super::*;
use super::palw_historical_state_v1::PalwHistoricalViewV1;
use crate::consensus::reader_store_io_error;
use kaspa_consensus_core::{
    palw_gc2::header::Gc2AcceptedAncestryV1,
    palw_native_resource_v1::{NativeChainStateV1, NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_state_v2::moe3_award::gc2_confirmation::{Gc2AnchorAwardOpeningV1, Gc2ConfirmationRequestV1,
        Gc2ConfirmationOpeningV1,Gc2ConfirmationOutcomeV1,Gc2ConfirmationSearchV1,
        MinimalFollowOnCursorV1,MinimalRewardSourceProofV1,MinimalSourceWatchV1,prepare_minimal_source_confirmation_v1},
};
use std::io;
use kaspa_consensus_core::pq_accounts::auth_limits::{ReadCost, ReadMark, with_history_restore};
type Key = (BlockHash, Hash64, BlockHash);
type OpeningKey=(BlockHash,Hash64,BlockHash,u8,bool);
struct CachedOpening {
    opening: Gc2AnchorAwardOpeningV1,
    debit: Option<ReadCost>,
}
type ProjectionPage = parking_lot::Mutex<Option<Box<MinimalFollowOnCursorV1>>>;
struct SourceSearch {
    search:Gc2ConfirmationSearchV1,
    debit: Option<ReadCost>,
    // Monitoring and metered admission pin incomplete pages to one selected cut.
    observation_cut: Option<(BlockHash, Hash64, u64)>,
    projection: Option<Arc<ProjectionPage>>,
    _workspace:Option<NativeDemandLeaseV1>,
}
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
    ready: BTreeMap<OpeningKey, Entry<CachedOpening>>,
    source_search: BTreeMap<(Key, bool, bool), Entry<Arc<SourceSearch>>>,
}
fn pending(why: impl std::fmt::Display) -> io::Error { io::Error::new(io::ErrorKind::WouldBlock, why.to_string()) }
fn invalid(why: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }
fn book<K:Ord+Copy,T>(rows: &mut BTreeMap<K, Entry<T>>, maximum: usize) -> io::Result<Option<NativeDemandLeaseV1>> {
    if maximum == 0 { return Err(invalid("GC2 history has zero native workspace")); }
    if rows.len() >= maximum {
        let old = *rows.iter().min_by_key(|(_, v)| v.used).expect("non-empty cache").0;
        rows.remove(&old);
    }
    reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<K, Entry<T>>() as u64).map_err(pending)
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
    fn remember(&mut self, key: OpeningKey, maximum: usize, value: Gc2AnchorAwardOpeningV1, start: Option<ReadMark>) -> io::Result<Gc2AnchorAwardOpeningV1> {
        let debit = start.map(ReadMark::since).transpose()?;
        let lease = book(&mut self.ready, maximum)?;
        if let Some(owner) = &lease { owner.materialized_v1(); }
        self.ready.insert(key, Entry { value: CachedOpening { opening: value.clone(), debit }, used: self.tick, _ticket: lease });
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
        // A local rewind may hit history at any point. The resulting
        // authorization debit is tied to the exact anchor and profile.
        let start = ReadMark::current();
        let done_key = (request.claim(), path.child().parent_palw_commitment(), anchor, request.origin_kind(), start.is_some());
        if let Some(row) = cache.ready.get_mut(&done_key) {
            row.used = tick;
            self.check_palw_historical_view_v1(&view)?;
            if let Some(cost) = row.value.debit { cost.replay()?; }
            return Ok(row.value.opening.clone());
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
                self.request_gc2_resolution();
                return Err(pending("GC2 monetary anchor starts in its next full history slice"));
            }
            *budget = 0;
            match with_history_restore(|| self.palw_historical_parent_checked_v1(&path.child())) {
                Ok(owner) => {
                    let opening = request.open_anchor_award(path, &owner.state_owner(), &self.native_redemption_params_v33)?;
                    self.check_palw_historical_state_v1(&owner)?;
                    self.check_palw_historical_view_v1(&view)?;
                    return cache.remember(done_key, maximum, opening, start);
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
            let next = with_history_restore(|| revert_one(r, link.parent(), root, &delta, params))?;
            if self.palw_committed_root_v1(&next.state) != link.parent_palw_commitment() {
                return Err(invalid("GC2 rewind does not reproduce the accepted SecurityParent root"));
            }
            Ok(next)
        })?;
        self.check_palw_historical_view_v1(&view)?;
        if !complete {
            self.request_gc2_resolution();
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
        cache.remember(done_key, maximum, opening, start)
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

impl VirtualStateProcessor {
    /// Current selected-state proof for a new minimal Job, without funding or
    /// an invented monetary award. Local search hints carry no authority.
    pub(crate) fn minimal_reward_source_proof_v1(&self,state:&kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        reference:&kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,daa:u64)
        ->io::Result<Option<MinimalRewardSourceProofV1>> {
        self.gc2_checked_history_read_v1(||self.minimal_reward_source_proof_inner_v1(state,reference,daa,None))
    }
    fn minimal_reward_source_proof_inner_v1(&self,state:&kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        reference:&kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,daa:u64,
        watch: Option<&mut MinimalSourceWatchV1>)
        ->io::Result<Option<MinimalRewardSourceProofV1>> {
        let Some(finality)=state.minimal_native_final_receipt(reference.claim)? else{return Ok(None)};
        let point=state.last_point().ok_or_else(||invalid("minimal issuance lacks selected source point"))?;
        if self.gc2_palw_inner_root_checked_v1(point.block)?!=state.state_root() {
            return Err(invalid("minimal issuance source is not the accepted selected state"))
        }
        let profile=self.native_redemption_params_v33.isolated_gc2_profile()
            .ok_or_else(||invalid("minimal source lacks adopted GC2 history"))?;
        let view=self.palw_historical_view_checked_v1()?;
        let scope=(profile.id(),view);
        // Reuse only discovery hints across later tips; each candidate is
        // opened again against this request's exact accepted ancestry/root.
        // A proof request must not repeatedly consume the one last page
        // needed by the monitor. Both still share the same cache ceiling.
        // A metered candidate never imports a diagnostic cursor. Replay
        // every finished page's cost before following its position. This
        // excludes the already re-opened owner, never the page's checks.
        let start = ReadMark::current();
        let key=((reference.claim,finality.id(),finality.block()),watch.is_some(),start.is_some());
        let cut=(watch.is_some() || start.is_some()).then(|| (point.block,state.state_root(),daa));
        let previous={
            let mut cache=self.gc2_maturity_rewinds.lock();
            if cache.scope!=Some(scope){*cache=Gc2MaturityRewindsV1{scope:Some(scope),..Default::default()};}
            cache.tick=cache.tick.saturating_add(1);let tick=cache.tick;
            cache.source_search.get_mut(&key).map(|entry|{entry.used=tick;Arc::clone(&entry.value)})
        };
        let hints=previous.as_ref().filter(|p| {
            if start.is_some() {
                metered_resume(p.observation_cut, cut, p.search.has_more(), p.debit.is_some())
            } else {
                resume_sweep(p.observation_cut, cut, p.search.has_more())
            }
        });
        if let Some(cost) = hints.and_then(|p| p.debit) { cost.replay()?; }
        let opening=prepare_minimal_source_confirmation_v1(state,reference,daa,hints.map(|p|&p.search))?;
        let Gc2ConfirmationOpeningV1::Prepared(request)=opening else{return Ok(None)};
        let result=self.selected_confirmation_v1(&request,state)?;
        self.check_palw_historical_view_v1(&view)?;
        match result {
            Gc2ConfirmationOutcomeV1::Satisfied(proof)=>{
                let proof=proof.into_minimal_source_proof(&request)?;
                proof.check_source(state,reference,daa)?;
                Ok(Some(proof))
            },
            Gc2ConfirmationOutcomeV1::Pending(_)=>Ok(None),
            Gc2ConfirmationOutcomeV1::Progress(search)=>{
                let continue_search=search.has_more();
                let bytes=search.retained_capacity().checked_mul(std::mem::size_of::<Hash64>())
                    .and_then(|n|n.checked_add(std::mem::size_of::<SourceSearch>()+std::mem::size_of::<ProjectionPage>()+8*std::mem::size_of::<usize>()))
                    .ok_or_else(||pending("minimal source search memory overflow"))?;
                let workspace=reserve_native_pending_requests_v1(bytes as u64).map_err(pending)?;
                let mut cache=self.gc2_maturity_rewinds.lock();
                if cache.scope!=Some(scope){return Err(pending("minimal source history view changed"))}
                let maximum=(profile.manifest().certification.max_observed_certificates as usize)
                    .checked_add(profile.manifest().history.max_parent_reads as usize)
                    .ok_or_else(||invalid("minimal source history bound overflow"))?;
                // An older diagnostic read must not rewind a newer search page.
                if !same_cursor(previous.as_ref(), cache.source_search.get(&key).map(|e| &e.value)) {
                    // The regular proof caller still observes no proof on this page.
                    if let Some(observation) = watch {
                        *observation = MinimalSourceWatchV1::Scanning;
                    }
                    return Ok(None);
                }
                // A replacement owns the same cache slot. Evicting another
                // source on every page can starve a second long-lived duty.
                let ticket = if let Some(prior) = cache.source_search.remove(&key) {
                    prior._ticket
                } else {
                    book(&mut cache.source_search,maximum)?
                };
                let debit = start.map(ReadMark::since).transpose()?;
                let projection = cut.filter(|_|watch.is_some()).map(|_| previous.as_ref().filter(|p| p.observation_cut==cut)
                    .and_then(|old| old.projection.clone()).unwrap_or_default());
                let value=Arc::new(SourceSearch{search,observation_cut:cut,projection,debit,_workspace:workspace});
                if let Some(owner)=&value._workspace{owner.materialized_v1()}
                if let Some(owner)=&ticket{owner.materialized_v1()}
                let used=cache.tick;
                cache.source_search.insert(key,Entry{value:Arc::clone(&value),used,_ticket:ticket});
                drop(cache);
                if continue_search{self.request_gc2_resolution();}
                if let Some(observation) = watch {
                    // All pending-work probes share one independent read budget.
                    // Never retain the rewind mutex while opening another path.
                    let mut remaining = profile.manifest().history.max_parent_reads;
                    let page = value.projection.as_ref().ok_or_else(||invalid("missing follow-on monitor owner"))?;
                    let Some(mut cursor) = page.try_lock() else {
                        *observation = MinimalSourceWatchV1::Scanning;
                        return Ok(None);
                    };
                    // A concurrent search can replace the Arc before this
                    // probe runs. It must not roll back a newer page. Other
                    // readers never wait on this source-local projection.
                    let current = || {
                        let cache = self.gc2_maturity_rewinds.lock();
                        cache.scope == Some(scope)
                            && same_cursor(Some(&value), cache.source_search.get(&key).map(|e| &e.value))
                    };
                    if !current() {
                        *observation = MinimalSourceWatchV1::Scanning;
                        return Ok(None);
                    }
                    let page = request.minimal_follow_on_page(&value.search, &mut cursor, |low, high| {
                        Ok(self.gc2_route_budget_v1(profile, low, high, false, view, &mut remaining)?.distance.is_some())
                    });
                    self.check_palw_historical_view_v1(&view)?;
                    *observation = if current() { page? } else { MinimalSourceWatchV1::Scanning };
                }
                Ok(None)
            },
        }
    }
    pub(crate) fn minimal_reward_source_ready_v1(&self,state:&kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        reference:&kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,daa:u64)
        ->io::Result<bool> {
        Ok(self.minimal_reward_source_proof_v1(state,reference,daa)?.is_some())
    }

    pub(super) fn observe_minimal_reward_source_v1(&self,state:&kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        reference:&kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,daa:u64,
        watch: &mut MinimalSourceWatchV1) -> io::Result<bool> {
        self.gc2_checked_history_read_v1(|| {
            Ok(self.minimal_reward_source_proof_inner_v1(state,reference,daa,Some(watch))?.is_some())
        })
    }
}

fn metered_resume<T: PartialEq>(previous: Option<T>, current: Option<T>, incomplete: bool, charged: bool) -> bool {
    charged && incomplete && current.is_some() && previous == current
}

// Incomplete diagnostic pages cannot cover new Work inserted before
// their cursor, even on simple extension. Completed hints start at zero,
// and ordinary proof discovery still reopens every retained key.
fn resume_sweep<T: PartialEq>(previous: Option<T>, current: Option<T>, incomplete: bool) -> bool {
    !incomplete || previous == current
}

#[test]
fn metered_history_only_resumes_an_accounted_page_at_the_exact_parent_root_and_daa() {
    let cut = Some((8, 9, 10));
    assert!(metered_resume(cut, cut, true, true));
    for other in [None, Some((7, 9, 10)), Some((8, 11, 10)), Some((8, 9, 12))] {
        assert!(!metered_resume(cut, other, true, true));
        assert!(!metered_resume(other, cut, true, true));
    }
    assert!(!metered_resume(cut, cut, false, true));
    assert!(!metered_resume(cut, cut, true, false));
    assert!(!metered_resume::<u8>(None, None, true, true));
}

#[test]
fn growing_tip_and_same_clock_replacement_reopen_the_monitor_but_keep_regular_discovery() {
    let selected = Some((3, 4, 10));
    assert!(resume_sweep(selected, selected, true));
    for changed in [Some((4, 5, 11)), Some((9, 7, 10)), Some((3, 6, 10)), Some((3, 4, 11))] {
        assert!(!resume_sweep(selected, changed, true));
        assert!(resume_sweep(selected, changed, false));
    }
    assert!(resume_sweep::<u64>(None, None, true));
    assert!(!resume_sweep(None, selected, true));
}

fn same_cursor<T>(previous: Option<&Arc<T>>, current: Option<&Arc<T>>) -> bool {
    match (previous, current) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

#[test]
fn a_late_source_probe_never_replaces_a_newer_page_or_an_evicted_scope() {
    let a = Arc::new(7);
    let b = Arc::new(7);
    assert!(same_cursor::<u64>(None, None));
    assert!(same_cursor(Some(&a), Some(&Arc::clone(&a))));
    assert!(!same_cursor(Some(&a), Some(&b)));
    assert!(!same_cursor(Some(&a), None));
    assert!(!same_cursor(None, Some(&b)));
}
