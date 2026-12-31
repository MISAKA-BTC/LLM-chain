//! Fixed-size continuation per active query, retained across resource-bounded
//! service turns. No partial walk or previous import generation is a proof.
use super::palw_historical_state_v1::PalwHistoricalViewV1;
use super::*;
use crate::consensus::reader_store_io_error;
use kaspa_consensus_core::{
    palw_gc2::{
        SecurityAnchorOrder,
        credit::CertifiedCreditIndex,
        header::{Gc2AcceptedAncestryV1, Gc2AcceptedWalkV1},
        profile::Gc2Profile,
    },
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
};
use kaspa_math::Uint512;
use std::io;
fn unavailable(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, why.to_string())
}
fn invalid(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}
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

type Key = (BlockHash, BlockHash, bool);
#[derive(Clone, Copy)]
struct Cycle {
    mark: BlockHash,
    stride: u64,
    offset: u64,
}
impl Cycle {
    fn new(id: BlockHash) -> Self {
        Self { mark: id, stride: 1, offset: 0 }
    }
    fn advance(&mut self, next: BlockHash) -> io::Result<()> {
        if next == self.mark || next == BlockHash::default() {
            return Err(invalid("GC2 zero or cyclic history"));
        }
        self.offset += 1;
        if self.offset == self.stride {
            self.mark = next;
            self.stride = self.stride.checked_mul(2).ok_or_else(|| invalid("GC2 history coordinate overflow"))?;
            self.offset = 0;
        }
        Ok(())
    }
}
#[derive(Clone, Copy)]
pub(super) struct Relation {
    pub distance: Option<u64>,
    pub witness: Option<Gc2AcceptedAncestryV1>,
}
#[derive(Clone, Copy)]
struct Walk {
    at: BlockHash,
    length: u64,
    cycle: Cycle,
    proof: Gc2AcceptedWalkV1,
    out: Option<Relation>,
}
struct Entry {
    walk: Walk,
    used: u64,
    _ticket: Option<NativeDemandLeaseV1>,
}
#[derive(Clone, Copy)]
struct Candidate {
    anchor: BlockHash,
    at: BlockHash,
    cycle: Cycle,
    score: Uint512,
    depth: u64,
    confirmed: Option<BlockHash>,
}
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
            if overflow {
                return Err(invalid("GC2 credit score overflow"));
            }
            self.score = score;
            self.depth = self.depth.checked_add(1).ok_or_else(|| invalid("GC2 credited depth overflow"))?;
            parent
        };
        self.cycle.advance(next)?;
        self.at = next;
        Ok(self)
    }
}
struct Score {
    root: Hash64,
    after: Option<BlockHash>,
    current: Option<Candidate>,
    best: SecurityAnchorOrder,
    confirmed: BlockHash,
    done: bool,
}
#[derive(Default)]
pub(super) struct Gc2Walks {
    scope: Option<(Hash64, PalwHistoricalViewV1)>,
    ticks: u64,
    routes: BTreeMap<Key, Entry>,
    score: Option<Score>,
}
impl Gc2Walks {
    fn start(&mut self, profile: Gc2Profile, view: PalwHistoricalViewV1) {
        if self.scope != Some((profile.id(), view)) {
            *self = Self { scope: Some((profile.id(), view)), ..Default::default() };
        }
    }
}
impl VirtualStateProcessor {
    fn gc2_walk_retry_v1(&self) -> io::Error {
        let _ = self.gc2_resolve_sender.try_send(VirtualStateProcessingMessage::ReevaluateGc2);
        unavailable("GC2 authenticated history continues in the next bounded slice")
    }
    fn gc2_route_retry_v1(&self, progress: u64, view: PalwHistoricalViewV1) -> io::Error {
        let _ = self.gc2_resolve_sender.try_send(VirtualStateProcessingMessage::ReevaluateGc2);
        io::Error::new(io::ErrorKind::WouldBlock, Gc2RouteContinuationV1 { progress, scope: view.chain_history_scope_v1() })
    }
    pub(super) fn gc2_route_v1(&self, profile: Gc2Profile, low: BlockHash, high: BlockHash, declared: bool) -> io::Result<Relation> {
        let view = self.palw_historical_view_checked_v1()?;
        self.gc2_route_captured_v1(profile, low, high, declared, view)
    }

    /// Same accepted-link truth, reservation and resumable walk as ordinary
    /// history. A storage-only import validator supplies its exact native
    /// session capture; a different active session or pruning point resets it.
    /// This does not publish a stable historical owner or accept partial work.
    pub(super) fn gc2_route_captured_v1(
        &self,
        profile: Gc2Profile,
        low: BlockHash,
        high: BlockHash,
        declared: bool,
        view: PalwHistoricalViewV1,
    ) -> io::Result<Relation> {
        self.check_palw_historical_capture_v1(&view)?;
        let mut guard = self.gc2_ancestry.lock();
        guard.start(profile, view);
        let key = (low, high, declared);
        guard.ticks = guard.ticks.saturating_add(1);
        let tick = guard.ticks;
        if !guard.routes.contains_key(&key) {
            let cap = u64::from(profile.manifest().certification.max_observed_certificates)
                + u64::from(profile.manifest().history.max_parent_edges)
                + u64::from(profile.manifest().history.max_parent_reads)
                + 8;
            if guard.routes.len() as u64 >= cap {
                let old = *guard
                    .routes
                    .iter()
                    .min_by_key(|(_, row)| row.used)
                    .ok_or_else(|| unavailable("GC2 route workspace unavailable"))?
                    .0;
                guard.routes.remove(&old);
            }
            let ticket =
                reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Key, Entry>() as u64).map_err(unavailable)?;
            let route = Walk { at: high, length: 0, cycle: Cycle::new(high), proof: Gc2AcceptedWalkV1::new(profile, high), out: None };
            guard.routes.insert(key, Entry { walk: route, used: tick, _ticket: ticket });
        }
        let entry = guard.routes.get_mut(&key).expect("inserted or existing");
        entry.used = tick;
        let mut walk = entry.walk;
        for _ in 0..profile.manifest().history.max_parent_reads {
            if walk.out.is_some() {
                break;
            }
            if walk.at == low {
                let header = self.headers_store.get_header(low).map_err(reader_store_io_error)?;
                let witness = if !declared && profile.active_at(header.daa_score) {
                    let anchor = self.gc2_accepted_link_inner_checked_v1(low)?;
                    if walk.length == 0 {
                        None
                    } else {
                        Some(walk.proof.finish(anchor).ok_or_else(|| invalid("GC2 direct child proof is not contiguous"))?)
                    }
                } else {
                    None
                };
                walk.out = Some(Relation { distance: Some(walk.length), witness });
                break;
            }
            if walk.at != high
                && let Some(suffix) = guard.routes.get(&(low, walk.at, declared)).and_then(|e| e.walk.out)
            {
                let distance = suffix
                    .distance
                    .map(|d| d.checked_add(walk.length).ok_or_else(|| invalid("GC2 route length overflow")))
                    .transpose()?;
                let witness = suffix
                    .witness
                    .map(|w| walk.proof.join(w).ok_or_else(|| invalid("GC2 joined proof changes branch")))
                    .transpose()?;
                walk.out = Some(Relation { distance, witness });
                break;
            }
            if walk.at == self.genesis.hash || !self.reachability_service.try_is_dag_ancestor_of(low, walk.at).map_err(unavailable)? {
                walk.out = Some(Relation { distance: None, witness: None });
                break;
            }
            let header = self.headers_store.get_header(walk.at).map_err(reader_store_io_error)?;
            let next = if declared {
                self.gc2_declared_parent_inner_checked_v1(walk.at)?
            } else if profile.active_at(header.daa_score) {
                let link = self.gc2_accepted_link_inner_checked_v1(walk.at)?;
                if !walk.proof.push(link) {
                    return Err(invalid("GC2 source availability changed its selected parent"));
                }
                link.parent()
            } else {
                self.gc2_security_parent_inner_checked_v1(walk.at)?
            };
            walk.cycle.advance(next)?;
            walk.at = next;
            walk.length = walk.length.checked_add(1).ok_or_else(|| invalid("GC2 route length overflow"))?;
        }
        self.check_palw_historical_capture_v1(&view)?;
        guard.routes.get_mut(&key).expect("route is locked").walk = walk;
        walk.out.ok_or_else(|| self.gc2_route_retry_v1(walk.length, view))
    }

    pub(crate) fn gc2_checked_child_on_path_v1(&self, anchor: BlockHash, tip: BlockHash) -> io::Result<Option<Gc2AcceptedAncestryV1>> {
        let profile = self.native_redemption_params_v33.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
        let route = self.gc2_route_v1(profile, anchor, tip, false)?;
        if route.distance.is_some_and(|n| n > 0) && route.witness.is_none() {
            return Err(invalid("requested GC2 anchor lacks accepted native link"));
        }
        Ok(route.witness)
    }

    pub(super) fn gc2_credit_heads_v1(
        &self,
        profile: Gc2Profile,
        index: &CertifiedCreditIndex,
        root: Hash64,
    ) -> io::Result<(BlockHash, BlockHash)> {
        let bootstrap = profile.manifest().bootstrap.block;
        let view = self.palw_historical_view_checked_v1()?;
        let mut guard = self.gc2_ancestry.lock();
        guard.start(profile, view);
        if guard.score.as_ref().is_none_or(|s| s.root != root) {
            guard.score = Some(Score {
                root,
                after: None,
                current: None,
                best: SecurityAnchorOrder { anchor: bootstrap, score: index.own(bootstrap) },
                confirmed: bootstrap,
                done: false,
            });
        }
        let score = guard.score.as_mut().expect("initialized");
        for _ in 0..profile.manifest().history.max_parent_reads {
            if score.done {
                break;
            }
            if score.current.is_none() {
                let Some(anchor) = index.next_credited_anchor(score.after) else {
                    score.done = true;
                    break;
                };
                score.after = Some(anchor);
                if anchor == bootstrap {
                    continue;
                }
                score.current =
                    Some(Candidate { anchor, at: anchor, cycle: Cycle::new(anchor), score: Uint512::ZERO, depth: 0, confirmed: None });
            }
            let lane = score.current.expect("started above");
            let own = index.own(lane.at);
            if lane.at == bootstrap {
                let (sum, overflow) = lane.score.overflowing_add(own);
                if overflow {
                    return Err(invalid("GC2 credit score overflow"));
                }
                let order = SecurityAnchorOrder { anchor: lane.anchor, score: sum };
                if order.compare(&score.best).is_gt() {
                    score.best = order;
                    score.confirmed = lane.confirmed.unwrap_or(bootstrap);
                }
                score.current = None;
                continue;
            }
            if lane.at == self.genesis.hash {
                return Err(invalid("GC2 credit history ended before the adopted bootstrap"));
            }
            let next = lane.advance(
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
            )?;
            score.current = Some(next);
        }
        self.check_palw_historical_view_v1(&view)?;
        if score.done { Ok((score.best.anchor, score.confirmed)) } else { Err(self.gc2_walk_retry_v1()) }
    }
}

#[cfg(test)]
mod credit_transition_tests {
    use super::*;

    #[test]
    fn first_certified_work_crosses_two_pre_activation_parents_without_crediting_them() {
        let id = BlockHash::from_u64_word;
        let bootstrap = id(3710);
        let first_work = id(3713);
        let lane = Candidate {
            anchor: first_work,
            at: first_work,
            cycle: Cycle::new(first_work),
            score: Uint512::ZERO,
            depth: 0,
            confirmed: None,
        };
        // The accepted v3 parent at 3713 is the final pre-activation block.
        let credited = |block| {
            if block == first_work { Ok(id(3712)) } else { Err(invalid("no accepted v3 link")) }
        };
        let historical = |block| {
            if block == id(3712) {
                Ok(id(3711))
            } else if block == id(3711) {
                Ok(bootstrap)
            } else {
                Err(unavailable("missing selected parent"))
            }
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
