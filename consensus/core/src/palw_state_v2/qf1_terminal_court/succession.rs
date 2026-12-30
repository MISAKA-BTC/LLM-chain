//! RFC-0006 §4.1, §9.7 and §9.8. One append-only history per transition.
//! The selected table is authoritative. Never resume a seat or a start from
//! a holder's private cache. The raw history is a Borsh byte vector, so the
//! ordinary native writer quotes the exact retained bytes and the old value.
use super::{TABLE, public_key};
use crate::{
    Hash64,
    config::params::Params,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, PalwDeltaEntryV2, PalwStateV2Error, TransitionBuilder},
    palw_tb1::{
        common_role::{
            CommonRoleSeat, CommonRoleTerms,
            handover::{
                conditional::{Accepted, StoredApproval},
                restart::succession::{
                    Route, Transition,
                    election::{Contract, Election, Purpose, ReturnFreeze, StoredElection},
                    registration::{History, StoredRegistration},
                    start::{Capacity, Record, Selected, Start, State, Stop},
                },
            },
            intent::succession::Roster,
            promotion::{Outcome, Position, Registration, Status},
        },
        stage_capacity::{self, Resources},
        vss_public::successor_ready::CommonVssEpoch,
    },
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

mod admission;
pub(crate) use admission::AdmissionIndex;
pub use native::CheckedSuccession;
mod native;
pub(in crate::palw_state_v2) use native::check_delta;
pub(super) use native::{SLOT, validate_snapshot};

pub(super) const ROW: &[u8; 8] = b"TB1SUC01";
// The frame itself, including the outer Vec length, must fit a native aux value.
pub(super) const MAX_ROW: usize = crate::palw_state_auth_map_v1::AUTH_MAP_MAX_VALUE_LEN_V1 as usize - 4;
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected TB1 succession history")
}
fn ensure(value: bool) -> io::Result<()> {
    if value { Ok(()) } else { Err(invalid()) }
}
fn after(later: Position, earlier: Position) -> bool {
    later.reached(earlier) && later.edge > earlier.edge && later.blue - earlier.blue >= later.edge - earlier.edge
}
fn covers(later: Position, earlier: Position) -> bool {
    later == earlier || after(later, earlier)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Cut {
    pub block: Hash64,
    pub at: Position,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Edge {
    pub parent: Hash64,
    pub child: Cut,
    pub stable: Cut,
}

impl Edge {
    fn valid(&self, previous: Option<Self>) -> io::Result<()> {
        let Self { parent, child, stable } = *self;
        ensure(
            ![parent, child.block, stable.block].contains(&Hash64::default())
                && child.block != parent
                && child.block != stable.block
                && after(child.at, stable.at)
                && (child.at.edge - stable.at.edge == 1) == (parent == stable.block),
        )?;
        if let Some(old) = previous {
            ensure(
                ![old.child.block, old.parent, old.stable.block].contains(&child.block)
                    && after(child.at, old.child.at)
                    && (child.at.edge - old.child.at.edge == 1) == (parent == old.child.block)
                    && covers(stable.at, old.stable.at)
                    && (stable.at == old.stable.at) == (stable.block == old.stable.block)
                    && (stable.at.edge == old.child.at.edge) == (stable.block == old.child.block)
                    && (stable.at.edge != old.child.at.edge || stable.at == old.child.at),
            )?;
        }
        Ok(())
    }

    fn selected(&self, params: &Params, state: &PalwChainStateV2, transition: Transition) -> io::Result<()> {
        self.valid(None)?;
        let parent = state.last_point().ok_or_else(invalid)?;
        ensure(
            transition.network == Transition::network_id(params.net)
                && transition.genesis == params.genesis.hash
                && parent.block == self.parent
                && self.child.at.daa >= parent.daa_score
                && self.child.at.blue > parent.blue_score
                && self.stable.at.daa <= parent.daa_score
                && self.stable.at.blue <= parent.blue_score
                && (self.stable.block != parent.block
                    || (self.stable.at.daa, self.stable.at.blue) == (parent.daa_score, parent.blue_score))
                && params.palw_tb1_common_roles_active_at(self.child.at.daa),
        )
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
struct Population {
    roster: Roster,
    candidates: [Vec<CommonRoleSeat>; 2],
    root: Hash64,
    cut: Cut,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Budget {
    pub demand: Resources,
    pub opportunities: [u64; 3],
}

impl Budget {
    pub fn id(&self, transition: Transition, rules: Hash64) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        let data = borsh::to_vec(&(transition, rules, self)).expect("fixed resource commitment");
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/succession/resources/v1").chain_update(data).finalize().into())
    }
    fn check_live(&self, params: &Params, state: &PalwChainStateV2, daa: u64) -> io::Result<()> {
        let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
        ensure(policy.authenticated_handover)?;
        let mut room = match params.palw_winner_schedule_policy() {
            Some(p) => policy.partition.subtract(p.schedule_partition).ok_or_else(invalid)?,
            None => policy.partition,
        };
        if let Some(shared) = params.palw_shared_winner_mass_at(daa) {
            ensure(room.0[..2] == shared)?;
            let cap = params.palw_winner_service_capacity_at(daa).ok_or_else(invalid)?;
            let free = state.tb1_unlent_mass(daa, cap, shared).map_err(io::Error::other)?;
            room.0[..2].copy_from_slice(&free);
        }
        ensure(stage_capacity::existing_duties_fit(state, room.subtract(self.demand).ok_or_else(invalid)?)?)
    }
    fn room(&self, contract: &Contract, at: Position, end: Position) -> io::Result<Capacity> {
        ensure(self.id(contract.transition, contract.rules) == contract.reservations && end.reached(at))?;
        Ok(Capacity {
            source: contract.reservations,
            required: self.demand,
            available: self.demand,
            remaining: [end.daa - at.daa, end.blue - at.blue, end.edge - at.edge],
            opportunities: self.opportunities,
        })
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
struct Origin {
    edge: Edge,
    contract: Contract,
    population: Population,
    budget: Budget,
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
enum Action {
    Publish(Box<StoredElection>),
    Register(Purpose, Box<StoredRegistration>, Hash64),
    Approve(Purpose, Box<StoredApproval>),
    Start(Box<Start>),
    PrepareReturn(Box<(ReturnFreeze, Population)>),
    Expire,
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
struct Event {
    edge: Edge,
    action: Action,
}

struct Lane {
    draw: Election,
    publication: Cut,
    registrations: Vec<Registration>,
    originals: Vec<Box<StoredRegistration>>,
    root: Hash64,
    approval: Option<(Accepted, Box<StoredApproval>)>,
}

impl Lane {
    fn outcome(&self, key: Hash64, at: Position) -> io::Result<Outcome> {
        self.draw.roster().reopen(key, self.draw.ranked_keys(), &self.registrations, self.root, Some(at)).map_err(|_| invalid())
    }
}

/// Reconstructed only by replaying the authenticated original and all events.
pub struct SelectedSuccession {
    origin: Origin,
    record: Record,
    returning: Option<Box<(ReturnFreeze, Population)>>,
    lanes: [Option<Lane>; 3],
    last: Edge,
    edges: Vec<Edge>,
}

impl Origin {
    /// Upper bound for the longest branch, including four registrations per
    /// draw even if the ordinary cohort fails after collecting all four.
    /// Freeze both candidate lists before promising any of this space.
    fn retained_limit(&self) -> io::Result<u64> {
        use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN};
        let n = u64::from(self.contract.max_candidates);
        let seat = 64 + 64 + 4;
        let window = 6 * 8;
        let event = borsh::object_length(&self.edge)? as u64 + 1;
        let release = 4 + 1 + 8 + 4 + 4 * 66 + 4 + MLDSA87_SIGNATURE_LEN as u64;
        let publication = 5 * 64 + 1 + 5 * 4 + n * (seat + 64) + 4 * (66 + MLDSA87_PUBKEY_LEN as u64) + 4 + 3 * 8 + 4 * release;
        let registration = 1 + StoredRegistration::BYTES as u64 + 64;
        let approval = 1 + StoredApproval::BYTES as u64;
        let start = 1 + 64 + 4 * (1 + seat + 64 + 24 + 64) + 4 * 4 + 6 * 64 + 1 + 24;
        // The paired history allowance dominates a single return history.
        let returning = self.population.roster.history_reservation()? as u64
            + 8
            + n * seat
            + 64
            + borsh::object_length(&self.population.cut)? as u64
            + 3 * 64
            + 2 * 8
            + 4
            + n * window
            + 8
            + 2 * window;
        Ok(4 + borsh::object_length(self)? as u64
            + 3 * (event + publication)
            + 12 * (event + registration)
            + 2 * (event + approval)
            + 2 * (event + start)
            + event
            + returning
            + event)
    }
}

impl SelectedSuccession {
    pub fn record(&self) -> &Record {
        &self.record
    }
    pub fn contract(&self) -> &Contract {
        &self.origin.contract
    }
    pub fn last(&self) -> Edge {
        self.last
    }
    pub fn election(&self, purpose: Purpose) -> Option<&Election> {
        self.lanes[purpose as usize].as_ref().map(|lane| &lane.draw)
    }
    pub fn selected_seats(&self, purpose: Purpose, stable: Position) -> io::Result<Outcome> {
        let lane = self.lane(purpose)?;
        ensure(covers(stable, lane.publication.at))?;
        lane.outcome(self.record.key, stable)
    }
    fn lane(&self, purpose: Purpose) -> io::Result<&Lane> {
        self.lanes[purpose as usize].as_ref().ok_or_else(invalid)
    }
    fn population(&self, purpose: Purpose) -> io::Result<(&Population, usize)> {
        Ok(match purpose {
            Purpose::Ordinary => (&self.origin.population, 0),
            Purpose::Independent => (&self.origin.population, 1),
            Purpose::Return => (&self.returning.as_ref().ok_or_else(invalid)?.1, 0),
        })
    }
    fn terms(&self, purpose: Purpose) -> io::Result<CommonRoleTerms> {
        let (pool, index) = self.population(purpose)?;
        Ok(pool.roster.scope(index)?.terms.clone())
    }
    fn active(&self, purpose: Purpose) -> io::Result<Hash64> {
        match (&self.record.state, purpose) {
            (State::Pending, Purpose::Ordinary | Purpose::Independent) => Ok(self.origin.contract.holder_root),
            (State::Preparing(s, _), Purpose::Return) => Ok(s.holder_root),
            _ => Err(invalid()),
        }
    }
    fn new(origin: Origin) -> io::Result<Self> {
        let c = &origin.contract;
        let pool = &origin.population;
        origin.edge.valid(None)?;
        ensure(
            pool.cut == origin.edge.stable
                && c.closed == origin.edge.child.at.daa
                && pool.root != Hash64::default()
                && c.reservations == origin.budget.id(c.transition, c.rules)
                && !origin.budget.demand.0.contains(&0)
                && !origin.budget.opportunities.contains(&0),
        )?;
        pool.roster.validate_history()?;
        ensure(origin.retained_limit()? <= origin.budget.demand.0[5].min((MAX_ROW + 4) as u64))?;
        for i in 0..2 {
            let scope = pool.roster.scope(i)?;
            let lane = if i == 0 { &c.ordinary } else { &c.independent };
            pool.roster.reopen_frozen(i, &pool.candidates[i], pool.cut.block, pool.root, pool.cut.at, lane.candidates)?;
            ensure(
                scope.transition() == c.transition
                    && scope.rules == c.rules
                    && scope.authority == c.authority
                    && scope.recovery == (i == 1)
                    && scope.window.expired(pool.cut.at)
                    && scope.terms.max_candidates == c.max_candidates
                    && scope.policy == c.policy_id(),
            )?;
        }
        let record = Record::initial(c).map_err(|_| invalid())?;
        Ok(Self { last: origin.edge, edges: vec![origin.edge], origin, record, returning: None, lanes: Default::default() })
    }

    fn publish(&mut self, edge: Edge, proof: &StoredElection) -> io::Result<()> {
        let p = proof.purpose();
        let c = &self.origin.contract;
        ensure(
            self.lanes[p as usize].is_none()
                && self.active(p)? == proof.holder_root()
                && covers(edge.stable.at, self.origin.edge.child.at),
        )?;
        let returning = match (&self.record.state, p) {
            (State::Preparing(start, _), Purpose::Return) => Some((&self.returning.as_ref().ok_or_else(invalid)?.0, start.assignment)),
            _ => None,
        };
        let terms = match p {
            Purpose::Ordinary => &c.ordinary,
            Purpose::Independent => &c.independent,
            Purpose::Return => &returning.ok_or_else(invalid)?.0.lane,
        };
        ensure(proof.certificate_at() == edge.child.at.daa && (terms.release_from..terms.release_until).contains(&edge.child.at.daa))?;
        let draw = proof.reopen(c, returning).map_err(|_| invalid())?;
        let (pool, i) = self.population(p)?;
        pool.roster.validate_frozen(i, draw.roster(), draw.ranked_keys(), pool.cut.block, pool.root, pool.cut.at, terms.candidates)?;
        let root = draw.roster().registration_root(self.record.key, draw.ranked_keys(), &[]).map_err(|_| invalid())?;
        self.lanes[p as usize] =
            Some(Lane { draw, publication: edge.child, registrations: vec![], originals: vec![], root, approval: None });
        Ok(())
    }
    fn register(&mut self, edge: Edge, p: Purpose, original: Box<StoredRegistration>, root: Hash64) -> io::Result<()> {
        self.active(p)?;
        let c = &self.origin.contract;
        let lane = self.lane(p)?;
        ensure(
            covers(edge.stable.at, lane.publication.at)
                && self.lanes.iter().flatten().flat_map(|l| &l.originals).all(|r| r.txid() != original.txid()),
        )?;
        if p == Purpose::Independent {
            ensure(c.calendar.independent_after(edge.stable.at) && c.calendar.recovery_registration.contains(edge.child.at))?;
        }
        let (pool, _) = self.population(p)?;
        let row = original.reopen(&lane.draw, &pool.roster)?;
        ensure(row.accepted == edge.child.at && row.block == edge.child.block && row.slot < 4)?;
        let out = lane.outcome(self.record.key, edge.stable.at)?;
        let Status::Waiting(index) = out.status else { return Err(invalid()) };
        let slot = usize::from(row.slot);
        ensure(
            out.registered[slot].is_none()
                && lane.draw.roster().windows[index as usize].contains(row.accepted)
                && lane.draw.roster().ranked[out.ranks[slot] as usize] == row.seat,
        )?;
        let lane = self.lanes[p as usize].as_mut().ok_or_else(invalid)?;
        lane.registrations.push(row);
        lane.originals.push(original);
        lane.root = root;
        lane.outcome(self.record.key, edge.child.at)?;
        Ok(())
    }
    fn apply(&mut self, event: Event) -> io::Result<()> {
        let edge = event.edge;
        // Compare with all accepted points. A delayed stable cut can land
        // on any earlier child, including one far behind the latest event.
        for previous in &self.edges {
            edge.valid(Some(*previous))?;
            for cut in [edge.child, edge.stable] {
                for old in [previous.child, previous.stable] {
                    ensure(
                        (cut.block == old.block) == (cut.at.edge == old.at.edge) && (covers(cut.at, old.at) || covers(old.at, cut.at)),
                    )?;
                }
                ensure((cut.block == previous.parent) == (cut.at.edge == previous.child.at.edge - 1))?;
            }
        }
        let c = &self.origin.contract;
        match event.action {
            Action::Publish(proof) => self.publish(edge, &proof)?,
            Action::Register(p, original, root) => self.register(edge, p, original, root)?,
            Action::Approve(p, proof) => {
                let root = self.active(p)?;
                let lane = self.lane(p)?;
                ensure(
                    lane.approval.is_none()
                        && proof.block() == edge.child.block
                        && proof.parent() == edge.parent
                        && proof.at() == edge.child.at
                        && covers(edge.stable.at, lane.publication.at),
                )?;
                let statement = lane.draw.statement(c, &self.record.state).map_err(|_| invalid())?;
                let accepted = proof.reopen(&statement, root)?;
                self.lanes[p as usize].as_mut().ok_or_else(invalid)?.approval = Some((accepted, proof));
            }
            Action::Start(expected) => {
                let (record, start, _) = self.start(edge)?;
                ensure(*expected == start)?;
                self.record = record;
            }
            Action::PrepareReturn(data) => {
                let State::Recovering(start) = &self.record.state else { return Err(invalid()) };
                let (f, pool) = data.as_ref();
                pool.roster.validate_history()?;
                let s = pool.roster.scope(0)?;
                ensure(pool.candidates[1].is_empty() && !s.recovery)?;
                pool.roster.reopen_frozen(0, &pool.candidates[0], pool.cut.block, pool.root, pool.cut.at, f.lane.candidates)?;
                ensure(
                    pool.cut == edge.stable
                        && pool.root != Hash64::default()
                        && f.closed == edge.child.at.daa
                        && covers(edge.stable.at, start.at)
                        && pool.roster.scope(1).is_err()
                        && s.authority == start.assignment
                        && s.transition() == c.transition
                        && s.rules == c.rules
                        && s.terms.max_candidates == c.max_candidates
                        && s.policy == f.policy_id(c, start.assignment)
                        && s.window.open.reached(start.at)
                        && s.window.expired(pool.cut.at),
                )?;
                let plan = f.plan(c, start.assignment).map_err(|_| invalid())?;
                self.record = self.record.prepare_return(c, edge.child.at, plan).map_err(|_| invalid())?;
                self.returning = Some(data);
            }
            Action::Expire => self.record = self.record.expire(c, edge.stable.at).map_err(|_| invalid())?,
        }
        self.edges.push(edge);
        self.last = edge;
        Ok(())
    }
    fn start(&self, edge: Edge) -> io::Result<(Record, Start, CommonRoleTerms)> {
        let c = &self.origin.contract;
        let route = self.record.route(c, edge.child.at, edge.stable.at).map_err(|_| invalid())?;
        let (p, end) = match route {
            Route::Independent => (Purpose::Independent, c.calendar.recovery_start.close),
            Route::ReturnToService => (Purpose::Return, self.returning.as_ref().ok_or_else(invalid)?.0.start.close),
            Route::Ordinary => (Purpose::Ordinary, c.calendar.ordinary.close),
            Route::Replay => (Purpose::Ordinary, c.calendar.replay.close),
            Route::SameSuccessor => (Purpose::Ordinary, c.calendar.same_successor.close),
        };
        let lane = self.lane(p)?;
        let terms = self.terms(p)?;
        ensure(
            covers(edge.stable.at, lane.publication.at)
                && (terms.service_from_daa..terms.service_until_exclusive).contains(&edge.child.at.daa)
                && (p != Purpose::Independent || terms.service_until_exclusive <= c.calendar.recovery_term.close.daa),
        )?;
        let selected = Selected {
            stable: edge.stable.at,
            candidate: edge.child.at,
            block: edge.child.block,
            registration_root: lane.root,
            registrations: &lane.registrations,
            election: Some(&lane.draw),
            certificate: lane.approval.as_ref().map(|(a, s)| (a, s.keys())),
        };
        let room = self.origin.budget.room(c, edge.child.at, end)?;
        let record = self
            .record
            .start(c, Some(selected), &room, |r| {
                let i = lane.registrations.iter().position(|row| row == r).ok_or(Stop::History)?;
                Ok(lane.originals[i].binding().clone())
            })
            .map_err(|_| invalid())?;
        let start = match record.state {
            State::Recovering(s) | State::Started(s) | State::Returned(_, _, s) => s,
            _ => return Err(invalid()),
        };
        Ok((record, start, terms))
    }
}

#[cfg(test)]
mod tests;
