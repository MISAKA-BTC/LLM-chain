//! Fixed-size continuation per active query, retained across resource-bounded
//! service turns. No partial walk or previous import generation is a proof.
use super::*;
use super::palw_historical_state_v1::PalwHistoricalViewV1;
use crate::consensus::reader_store_io_error;
use kaspa_consensus_core::{palw_gc2::{profile::Gc2Profile,credit::CertifiedCreditIndex,SecurityAnchorOrder,
    header::{Gc2AcceptedWalkV1,Gc2AcceptedAncestryV1}},palw_native_resource_v1::{NativeDemandLeaseV1,reserve_native_pending_requests_v1,btree_node_envelope_bytes_v1}};
use kaspa_math::Uint512;
use std::io;
fn unavailable(why:impl std::fmt::Display)->io::Error{io::Error::new(io::ErrorKind::WouldBlock,why.to_string())}
fn invalid(why:impl std::fmt::Display)->io::Error{io::Error::new(io::ErrorKind::InvalidData,why.to_string())}
/// A completed bounded route slice, distinct from missing history or local
/// capacity. Restore callers may drive only this typed, advancing continuation.
#[derive(Debug)]
pub(super) struct Gc2RouteContinuationV1 {
    pub(super) progress: u64,
    pub(super) scope: kaspa_consensus_core::api::ChainHistoryScopeV1,
}
impl std::fmt::Display for Gc2RouteContinuationV1 {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("GC2 authenticated history continues in the next bounded slice")
    }
}
impl std::error::Error for Gc2RouteContinuationV1 {}

type Key=(BlockHash,BlockHash,bool);
#[derive(Clone,Copy)]
struct Cycle{mark:BlockHash,stride:u64,offset:u64}
impl Cycle{
    fn new(id:BlockHash)->Self{Self{mark:id,stride:1,offset:0}}
    fn advance(&mut self,next:BlockHash)->io::Result<()>{
        if next==self.mark||next==BlockHash::default(){return Err(invalid("GC2 zero or cyclic history"))}
        self.offset+=1;
        if self.offset==self.stride {self.mark=next;self.stride=self.stride.checked_mul(2).ok_or_else(||invalid("GC2 history coordinate overflow"))?;self.offset=0;}
        Ok(())
    }
}
#[derive(Clone,Copy)]
pub(super) struct Relation {
    pub distance: Option<u64>,
    pub witness: Option<Gc2AcceptedAncestryV1>,
    // Only a locator. The pre-activation scheduling reader must reopen
    // the legacy parent or the first accepted GC2 link before using it.
    pub successor: Option<BlockHash>,
}
#[derive(Clone,Copy)]
struct Walk{at:BlockHash,length:u64,successor:Option<BlockHash>,cycle:Cycle,proof:Gc2AcceptedWalkV1,out:Option<Relation>}
struct Entry{walk:Walk,covered:bool,used:u64,advanced:std::time::Instant,_ticket:Option<NativeDemandLeaseV1>}
#[derive(Clone,Copy)]
struct Candidate{anchor:BlockHash,at:BlockHash,cycle:Cycle,score:Uint512,depth:u64,confirmed:Option<BlockHash>}
impl Candidate {
    // Each invocation consumes one step of the caller's bounded historical walk.
    // An uncredited block can connect the execution history, but cannot add
    // credit or confirmation depth. Its canonical historical reader still
    // requires an ordinarily accepted link whenever its header is GC2-active.
    fn advance(
        mut self,
        own: Uint512,
        required_depth: u64,
        required_work: Uint512,
        credited_parent: impl FnOnce(BlockHash) -> io::Result<BlockHash>,
        historical_parent: impl FnOnce(BlockHash) -> io::Result<BlockHash>,
    ) -> io::Result<Self> {
        let next = if own == Uint512::ZERO {
            historical_parent(self.at)?
        } else {
            let parent = credited_parent(self.at)?;
            if self.confirmed.is_none() && self.depth >= required_depth && self.score >= required_work {
                self.confirmed = Some(self.at);
            }
            let (score, overflow) = self.score.overflowing_add(own);
            if overflow { return Err(invalid("GC2 credit score overflow")); }
            self.score = score;
            self.depth = self.depth.checked_add(1).ok_or_else(|| invalid("GC2 credited depth overflow"))?;
            parent
        };
        self.cycle.advance(next)?;
        self.at = next;
        Ok(self)
    }
}
#[path = "gc2_score_history.rs"]
mod score_history;
use score_history::Score;
#[derive(Default)]
pub(super) struct Gc2Walks{
    scope:Option<(Hash64,PalwHistoricalViewV1)>,ticks:u64,routes:BTreeMap<Key,Entry>,score:Option<Score>
}
fn reclaimable_route(complete: bool, covered: bool, length: u64, idle: std::time::Duration) -> bool {
    complete || covered || length == 0 || idle.as_secs() >= 300
}
impl Gc2Walks{
    // Count and byte admission are separate. An extended walk already
    // owns its joined suffix, so a stream of longer tips must not pin all
    // the older copies. Preserve the unfinished independent walks.
    fn release_cached_route(&mut self) -> bool {
        let victim = self.routes.iter().filter(|(_, row)|
            reclaimable_route(row.walk.out.is_some(), row.covered, row.walk.length, row.advanced.elapsed()))
            .min_by_key(|(_, row)| row.used).map(|(key, _)| *key);
        victim.is_some_and(|key| self.routes.remove(&key).is_some())
    }

    pub(super) fn expire(&mut self) {
        self.routes.retain(|_, row| row.advanced.elapsed().as_secs() < 300);
    }
    fn start(&mut self,profile:Gc2Profile,view:PalwHistoricalViewV1){
        if self.scope!=Some((profile.id(),view)){*self=Self{scope:Some((profile.id(),view)),..Default::default()};}
    }
}
#[derive(Debug)]
struct ScoreContinuation;
impl std::fmt::Display for ScoreContinuation {
    fn fmt(&self, out:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        out.write_str("GC2 credit history continues in the next bounded slice")
    }
}
impl std::error::Error for ScoreContinuation {}

/// A single pair of endpoints owns a cursor. A new certificate (or a paid
/// release lookup for the same certificate) starts a distinct walk at zero.
pub(super) fn resume_route<T>(
    scope: kaspa_consensus_core::api::ChainHistoryScopeV1,
    mut guard: impl FnMut() -> io::Result<()>,
    mut read: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    let mut progress = 0;
    loop {
        guard()?;
        match read() {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let Some(next) = e.get_ref().and_then(|x| x.downcast_ref::<Gc2RouteContinuationV1>())
                    .filter(|c| c.scope == scope && c.progress > progress) else { return Err(e) };
                progress = next.progress;
                std::thread::yield_now();
            }
            result => {
                guard()?;
                return result;
            }
        }
    }
}

impl VirtualStateProcessor {
    pub(super) fn gc2_recovery_guard_v1(&self, view: PalwHistoricalViewV1) -> io::Result<()> {
        if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if !crate::consensus::factory::inspecting_stopped_gc2_owner(&self.db) {
            crate::model::stores::gc2_bootstrap::freshness::ready(&self.native_redemption_params_v33, !self.gc2_archival_reader)?;
        }
        self.check_palw_historical_view_v1(&view)
    }

    pub(super) fn gc2_recovery_distance_v1(
        &self, profile: Gc2Profile, view: PalwHistoricalViewV1, anchor: BlockHash, high: BlockHash,
    ) -> io::Result<u64> {
        resume_route(view.chain_history_scope_v1(), || self.gc2_recovery_guard_v1(view),
            || self.gc2_route_captured_v1(profile, anchor, high, false, view))?
            .distance.ok_or_else(||invalid("GC2 historical point is outside the adopted route"))
    }

    pub(super) fn gc2_certificate_ancestor_v1(
        &self, restore: Option<PalwHistoricalViewV1>, low: BlockHash, high: BlockHash,
    ) -> io::Result<bool> {
        let read = || self.gc2_is_chain_ancestor_inner_checked_v1(low, high);
        match restore {
            Some(view) => resume_route(view.chain_history_scope_v1(), || self.gc2_recovery_guard_v1(view), read),
            None => read(),
        }
    }

    /// Only before workers start. Retry a typed native continuation, never a
    /// missing source, capacity, signature, or I/O failure. All sources must
    /// remain in the same physical generation for the entire verification.
    pub(crate) fn verify_recovery_v1(
        &self, profile: Gc2Profile, checkpoint: BlockHash, previous: Option<(BlockHash,BlockHash)>,
        reopening: Option<&crate::pipeline::pruning_processor::processor::PruningProcessor>,
    ) -> io::Result<()> {
        use crate::model::stores::gc2_bootstrap::recovery::availability::completed;
        let view = self.palw_historical_view_checked_v1()?;
        let guard = || self.gc2_recovery_guard_v1(view);
        let (_,state,sidecar) = self.lkg_virtual_state.load_gc2_versioned();
        guard()?;
        let row = sidecar.ok_or_else(||invalid("missing GC2 recovery publication"))?;
        row.check_view(profile,&state).map_err(completed)?;
        let confirmed = row.confirmed_head().ok_or_else(||invalid("unconfirmed recovery publication"))?;
        let require = |low,high| {
            let route = resume_route(view.chain_history_scope_v1(), guard, || self.gc2_route_v1(profile,low,high,false))?;
            if route.distance.is_some() { Ok(()) } else { Err(invalid("recovery changes accepted GC2 ancestry")) }
        };
        require(profile.manifest().bootstrap.block,checkpoint)?;
        require(checkpoint,row.ledger_tip)?;
        let served = view.chain_history_scope_v1().pruning_point;
        if served != self.genesis.hash {
            require(served,row.ledger_tip)?;
            if self.native_redemption_params_v33.palw_tx_profile_at(state.daa_score).is_some() {
                require(served,confirmed)?;
            }
        }
        require(row.secure_head,row.ledger_tip)?;
        if let Some((old_tip,old_confirmed))=previous {
            require(old_tip,checkpoint)?;
            require(old_confirmed,confirmed)?;
        }
        self.reopen_gc2_observations_v1(profile, view, row, reopening.is_some())?;
        self.gc2_replay_order_v1(profile, &state, row, &self.virtual_stores.read())?;
        // Drop the observed certificate index before materializing another
        // native state. Revalidate the separately served point on cold reopen.
        if let Some(processor) = reopening {
            // The original pinned page hashes no longer describe a live DB.
            // Open its current physical table against the accepted ledger.
            guard()?;
            let header = self.headers_store.get_header(row.ledger_tip).map_err(completed)?;
            crate::model::stores::gc2_bootstrap::recovery::verify_utxos(
                &self.db, &self.native_redemption_params_v33, &state, &header,
            )?;
            guard()?;
            processor.recover_gc2_serving()?;
        }
        self.validate_recovery_pruning_v1(served)?;
        // resume_stored_bodies drives the regular resolver even when only
        // the archive changed. This reader cannot publish credit.
        guard()
    }

    /// Reconstruct the immutable publication separately from the full
    /// observed set. A detached or unpublished certificate is never an
    /// excuse to expose a partial winner or to edit selected accounting.
    pub(super) fn reopen_gc2_observations_v1(
        &self, profile: Gc2Profile, view: PalwHistoricalViewV1,
        row: crate::model::stores::gc2_ledger::Gc2VirtualPublication, local_reopen: bool,
    ) -> io::Result<()> {
        use crate::model::stores::gc2_bootstrap::recovery::availability::completed;
        let guard = || self.gc2_recovery_guard_v1(view);
        guard()?;
        let pending_count = || self.gc2_certificate_archive.lock().pending_count(profile).map_err(completed);
        let unpublished = pending_count()?;
        let check_inventory = || {
            if pending_count()? != unpublished {
                return Err(crate::model::stores::gc2_bootstrap::recovery::availability::generation_changed(
                    "GC2 observations arrived during reopen",
                ));
            }
            Ok(())
        };
        if unpublished > 0 {
            if !local_reopen { return Err(invalid("unpublished observations in GC2 recovery source")); }
            // Only a reopened local DB can contain new, durable
            // observations between two publications. Authenticate all of them
            // before independently reconstructing the old published subset.
            let all = self.gc2_restore_index_v1(profile, view, false)?;
            let full = all.checked_index().map_err(|why|invalid(format!("GC2 pending credit: {why:?}")))?;
            full.root().map_err(|why|invalid(format!("GC2 pending credit root: {why:?}")))?;
            if all.len() != self.gc2_certificate_archive.lock().metadata_count(profile).map_err(completed)? as usize {
                check_inventory()?;
                return Err(invalid("GC2 recovery observations differ from durable inventory"));
            }
        }
        let observed = self.gc2_restore_index_v1(profile, view, unpublished > 0)?;
        check_inventory()?;
        let index = observed.checked_index().map_err(|why|invalid(format!("GC2 recovery credit: {why:?}")))?;
        let root = index.root().map_err(|why|invalid(format!("GC2 recovery credit root: {why:?}")))?;
        if root!=row.certified_index {return Err(invalid("reconstructed GC2 certificate index differs"));}
        let heads = loop {
            guard()?;
            match self.gc2_credit_heads_v1(profile,index,root) {
                Ok(heads) => break heads,
                Err(e) if e.get_ref().is_some_and(|x|x.is::<ScoreContinuation>()) => std::thread::yield_now(),
                Err(e) => return Err(e),
            }
        };
        check_reopened_heads(row.secure_head, row.confirmed_head(), heads)?;
        // The scan can evict an older route from the bounded LRU. Restore
        // this exact pair again before the final publication read.
        self.gc2_recovery_distance_v1(profile, view, row.secure_head, row.ledger_tip)?;
        if row.confirmed_head().is_some() {
            self.gc2_check_publication_index_v1(profile, Some(observed), unpublished)?;
        } else {
            // A legacy row has no safe tag. Check its old selection without
            // publishing a confirmation or borrowing one from a later view.
            let owner = self.palw_certificate_state_v1(row.ledger_tip, Some(view))?;
            owner.state().check_selected_gc2_credit_coverage_v1(profile, &observed)?;
            self.check_palw_historical_state_v1(&owner)?;
        }
        check_inventory()?;
        guard()
    }

    fn gc2_walk_retry_v1(&self)->io::Error{
        self.request_gc2_resolution();
        io::Error::new(io::ErrorKind::WouldBlock,ScoreContinuation)
    }
    fn gc2_route_retry_v1(&self, progress: u64, view: PalwHistoricalViewV1) -> io::Error {
        self.request_gc2_resolution();
        io::Error::new(io::ErrorKind::WouldBlock, Gc2RouteContinuationV1 { progress, scope: view.chain_history_scope_v1() })
    }
    pub(super) fn gc2_route_v1(&self,profile:Gc2Profile,low:BlockHash,high:BlockHash,declared:bool)->io::Result<Relation>{
        let view=self.palw_historical_view_checked_v1()?;
        self.gc2_route_captured_v1(profile,low,high,declared,view)
    }

    /// Same accepted-link truth, reservation and resumable walk as ordinary
    /// history. A storage-only import validator supplies its exact native
    /// session capture; a different active session or pruning point resets it.
    /// This does not publish a stable historical owner or accept partial work.
    pub(super) fn gc2_route_captured_v1(
        &self,profile:Gc2Profile,low:BlockHash,high:BlockHash,declared:bool,view:PalwHistoricalViewV1,
    )->io::Result<Relation>{
        let mut remaining = profile.manifest().history.max_parent_reads;
        self.gc2_route_budget_v1(profile, low, high, declared, view, &mut remaining)
    }

    pub(super) fn gc2_route_budget_v1(
        &self, profile: Gc2Profile, low: BlockHash, high: BlockHash, declared: bool,
        view: PalwHistoricalViewV1, remaining: &mut u32,
    ) -> io::Result<Relation> {
        self.check_palw_historical_capture_v1(&view)?;
        let mut guard=self.gc2_ancestry.lock();guard.start(profile,view);
        let key=(low,high,declared);
        guard.ticks=guard.ticks.saturating_add(1);let tick=guard.ticks;
        if !guard.routes.contains_key(&key){
            let cap=u64::from(profile.manifest().certification.max_observed_certificates)
                +u64::from(profile.manifest().history.max_parent_edges)+u64::from(profile.manifest().history.max_parent_reads)+8;
            use crate::model::stores::gc2_bootstrap::recovery::availability::{self, Wait};
            if guard.routes.len() as u64 >= cap && !guard.release_cached_route() {
                return Err(Wait::Memory.error("GC2 route workspace occupied"));
            }
            let ticket=reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Key,Entry>() as u64)
                .map_err(availability::native).inspect_err(|error| {
                    if Wait::classify(error) == Some(Wait::Memory) {
                        guard.release_cached_route();
                    }
                })?;
            let route=Walk{at:high,length:0,successor:None,cycle:Cycle::new(high),proof:Gc2AcceptedWalkV1::new(profile,high),out:None};
            guard.routes.insert(key,Entry{walk:route,covered:false,used:tick,advanced:std::time::Instant::now(),_ticket:ticket});
            if let Some(owner) = &guard.routes[&key]._ticket { owner.materialized_v1(); }
        }
        let entry=guard.routes.get_mut(&key).expect("inserted or existing");entry.used=tick;
        let mut walk=entry.walk;
        while walk.out.is_none() && *remaining > 0 {
            self.check_shutdown_boundary().map_err(|_| io::Error::from(io::ErrorKind::Interrupted))?;
            *remaining -= 1;
            if walk.at==low{
                let header=self.headers_store.get_header(low).map_err(reader_store_io_error)?;
                super::gc2_history_checked_v1::check_history_header_v1(&header, low)?;
                let witness=if !declared && profile.active_at(header.daa_score){
                    let anchor=self.gc2_accepted_link_inner_checked_v1(low)?;
                    if walk.length==0{None}else{Some(walk.proof.finish(anchor).ok_or_else(||invalid("GC2 direct child proof is not contiguous"))?)}
                }else{None};
                walk.out=Some(Relation{distance:Some(walk.length),witness,successor:walk.successor});break;
            }
            if walk.at!=high && let Some(suffix)=guard.routes.get(&(low,walk.at,declared)).and_then(|e|e.walk.out){
                let distance=suffix.distance.map(|d|d.checked_add(walk.length).ok_or_else(||invalid("GC2 route length overflow"))).transpose()?;
                let witness=suffix.witness.map(|w|walk.proof.join(w).ok_or_else(||invalid("GC2 joined proof changes branch"))).transpose()?;
                walk.out=Some(Relation{distance,witness,successor:suffix.successor});break;
            }
            if walk.at==self.genesis.hash || !self.reachability_service.try_is_dag_ancestor_of(low,walk.at)
                .map_err(super::gc2_history_checked_v1::reachability_error)?{
                walk.out=Some(Relation{distance:None,witness:None,successor:None});break;
            }
            let header=self.headers_store.get_header(walk.at).map_err(reader_store_io_error)?;
            super::gc2_history_checked_v1::check_history_header_v1(&header, walk.at)?;
            let next=if declared{self.gc2_declared_parent_inner_checked_v1(walk.at)?}
                else if profile.active_at(header.daa_score){
                    let link=self.gc2_accepted_link_inner_checked_v1(walk.at)?;
                    if !walk.proof.push(link){return Err(invalid("GC2 source availability changed its selected parent"))}
                    link.parent()
                }else{self.gc2_security_parent_inner_checked_v1(walk.at)?};
            if !declared && next == low { walk.successor = Some(walk.at); }
            walk.cycle.advance(next)?;walk.at=next;
            walk.length=walk.length.checked_add(1).ok_or_else(||invalid("GC2 route length overflow"))?;
            // A newer tip can reach a previously suspended accepted walk.
            // Skip only a segment whose start, profile, endpoint and direct
            // child are bound by the accepted chain. Never splice a declared
            // or mixed legacy walk. This also works at the last budget unit.
            if !declared && walk.at != high && walk.at != low
                && let Some(tail) = guard.routes.get(&(low, walk.at, false)).map(|e| e.walk)
                && tail.out.is_none() && tail.length > 0
                && walk.proof.append_segment(tail.proof, tail.at)
            {
                walk.length = walk.length.checked_add(tail.length).ok_or_else(|| invalid("GC2 resumed distance overflow"))?;
                guard.routes.get_mut(&(low, walk.at, false)).expect("joined route is locked").covered = true;
                walk.successor = tail.successor;
                walk.at = tail.at;
                walk.cycle = tail.cycle;
            }
            // Preserve the last completely authenticated edge even if the next
            // read stalls. A changed capture cannot reuse this scope.
            let row=guard.routes.get_mut(&key).expect("route is locked");
            row.walk=walk;
            row.covered = false;
            row.advanced=std::time::Instant::now();
        }
        self.check_palw_historical_capture_v1(&view)?;
        let row = guard.routes.get_mut(&key).expect("route is locked");
        row.walk = walk;
        if walk.out.is_some() { row.advanced = std::time::Instant::now(); }
        walk.out.ok_or_else(||self.gc2_route_retry_v1(walk.length, view))
    }

    pub(crate) fn gc2_checked_child_on_path_v1(&self,anchor:BlockHash,tip:BlockHash)->io::Result<Option<Gc2AcceptedAncestryV1>>{
        let profile=self.native_redemption_params_v33.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
        let route=self.gc2_route_v1(profile,anchor,tip,false)?;
        if route.distance.is_some_and(|n|n>0)&&route.witness.is_none(){return Err(invalid("requested GC2 anchor lacks accepted native link"))}
        Ok(route.witness)
    }

    pub(super) fn gc2_credit_heads_v1(&self,profile:Gc2Profile,index:&CertifiedCreditIndex,root:Hash64)->io::Result<(BlockHash,BlockHash)>{
        let bootstrap=profile.manifest().bootstrap.block;
        let view=self.palw_historical_view_checked_v1()?;
        let mut guard=self.gc2_ancestry.lock();guard.start(profile,view);
        if guard.score.as_ref().is_none_or(|s|s.root!=root){
            guard.score = Some(Score::new(root, bootstrap, index.own(bootstrap),
                profile.manifest().certification.max_observed_certificates));
        }
        let score=guard.score.as_mut().expect("initialized");
        for _ in 0..profile.manifest().history.max_parent_reads {
            if score.result().is_some() { break; }
            score.step(bootstrap, self.genesis.hash,
                |after| index.next_credited_anchor(after), |at| index.own(at),
                |lane, own| lane.advance(
                own,
                u64::from(profile.manifest().confirmation_depth),
                profile.confirmation_work(),
                |block| {
                    let link = self.gc2_accepted_link_inner_checked_v1(block)?;
                    if link.profile() != profile.id() || link.block() != block {
                        return Err(invalid("GC2 score changed original accepted history"));
                    }
                    Ok(link.parent())
                },
                |block| self.gc2_security_parent_inner_checked_v1(block),
            ))?;
        }
        self.check_palw_historical_view_v1(&view)?;
        score.result().ok_or_else(|| self.gc2_walk_retry_v1())
    }
}

fn check_reopened_heads(
    selected: BlockHash, confirmed: Option<BlockHash>, actual: (BlockHash, BlockHash),
) -> io::Result<()> {
    if selected != actual.0 || confirmed.is_some_and(|id| id != actual.1) {
        return Err(invalid("reconstructed GC2 credit heads differ"));
    }
    Ok(())
}

#[cfg(test)]
mod credit_transition_tests {
    use super::*;

    #[test]
    fn reopened_security_heads_never_use_the_winner_as_the_confirmation_frontier() {
        let h = Hash64::from_u64_word;
        let winner = h(4);
        let ancestor = h(2);
        let actual = (winner, ancestor);
        assert!(check_reopened_heads(winner, Some(ancestor), actual).is_ok());
        assert!(check_reopened_heads(winner, Some(winner), actual).is_err());
        assert!(check_reopened_heads(h(5), Some(ancestor), actual).is_err());
        assert!(check_reopened_heads(h(5), None, actual).is_err());
        assert!(check_reopened_heads(winner, None, actual).is_ok());
    }


    #[test]
    fn accepted_route_pressure_preserves_progress_until_completion_or_idle_expiry() {
        use std::time::Duration;
        assert!(!reclaimable_route(false, false, 1, Duration::from_secs(299)));
        assert!(reclaimable_route(false, true, 1, Duration::ZERO));
        assert!(reclaimable_route(false, false, 1, Duration::from_secs(300)));
        assert!(reclaimable_route(false, false, 0, Duration::ZERO));
        assert!(reclaimable_route(true, false, 2, Duration::ZERO));
    }

    #[test]
    fn cold_certificate_route_retries_only_advancing_same_generation() {
        use kaspa_consensus_core::api::ChainHistoryScopeV1;
        let scope = ChainHistoryScopeV1 { import_epoch: 4, pruning_point: BlockHash::from_u64_word(9) };
        let slice = |epoch, progress| io::Error::new(io::ErrorKind::WouldBlock,
            Gc2RouteContinuationV1 { scope: ChainHistoryScopeV1 { import_epoch: epoch, ..scope }, progress });
        for start in [600, 1] {
            let mut sequence = [Err(slice(4,start)), Err(slice(4,start+1)), Ok(73)].into_iter();
            assert_eq!(resume_route(scope, || Ok(()), || sequence.next().unwrap()).unwrap(), 73);
        }
        for error in [slice(4,4), slice(4,3), slice(5,6), unavailable("missing archive"), invalid("bad frame")] {
            let mut sequence = [Err(slice(4,4)), Err(error), Ok(())].into_iter();
            assert!(resume_route(scope, || Ok(()), || sequence.next().unwrap()).is_err());
            assert_eq!(sequence.len(),1);
        }
        let mut guards = [Ok(()),Err(unavailable("expired"))].into_iter();
        let mut sequence = [Err(slice(4,1)),Ok(())].into_iter();
        assert!(resume_route(scope, || guards.next().unwrap(), || sequence.next().unwrap()).is_err());
        assert_eq!(sequence.len(),1);
    }

    #[test]
    fn first_certified_work_crosses_two_pre_activation_parents_without_crediting_them() {
        let id = BlockHash::from_u64_word;
        let bootstrap = id(3710);
        let first_work = id(3713);
        let lane = Candidate { anchor: first_work, at: first_work, cycle: Cycle::new(first_work),
            score: Uint512::ZERO, depth: 0, confirmed: None };
        // The accepted v3 parent at 3713 is the final pre-activation block.
        let credited = |block| {
            if block == first_work { Ok(id(3712)) }
            else { Err(invalid("no accepted v3 link")) }
        };
        let historical = |block| {
            if block == id(3712) { Ok(id(3711)) }
            else if block == id(3711) { Ok(bootstrap) }
            else { Err(unavailable("missing selected parent")) }
        };
        let required = Uint512::from(6u64);
        let work = Uint512::from(2u64);
        let one = lane.advance(work, 2, required, credited, historical).unwrap();
        assert_eq!(one.at, id(3712));
        // Adding work to this legacy parent would require an accepted v3 link.
        assert!(one.advance(work, 2, required, credited, historical).is_err());
        let two = one.advance(Uint512::ZERO, 2, required, credited, historical).unwrap();
        let end = two.advance(Uint512::ZERO, 2, required, credited, historical).unwrap();
        assert_eq!((end.anchor, end.at, end.score, end.depth, end.confirmed), (first_work, bootstrap, work, 1, None));
        assert!(one.advance(Uint512::ZERO, 2, required, credited, |_| Err(unavailable("unavailable history"))).is_err());
    }
}
