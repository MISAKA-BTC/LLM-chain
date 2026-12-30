//! Selection, one-time start and custody transfer are one reversible record.
//! All selected inputs belong to the same branch. Local outages are not events.
use super::{
    Position, Route, Window,
    election::{Contract, Election, Purpose, inside},
    hash, populated,
};
use crate::palw_tb1::{bootstrap::Tb1BootstrapPlan, common_keys::CommonDutyKeyBinding, common_role::intent, qualification::Tb1Roster};
use crate::{
    Hash64,
    palw_tb1::{
        common_role::{
            handover::conditional::{Accepted, Statement},
            promotion::{Registration, Status},
        },
        stage_capacity::Resources,
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Start {
    pub route: Route,
    pub assignment: Hash64,
    pub seats: [Registration; 4],
    pub original_ranks: [u32; 4],
    pub registration_root: Hash64,
    pub election: Hash64,
    pub plan: Option<Hash64>,
    pub block: Hash64,
    pub at: Position,
    pub reservation: Hash64,
    pub holder_root: Hash64,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum State {
    Pending,
    Started(Start),
    Recovering(Start),
    Preparing(Start, ReturnPlan),
    Returned(Start, ReturnPlan, Start),
    Expired(Start, Option<ReturnPlan>),
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Record {
    pub key: Hash64,
    pub contract: Hash64,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ReturnPlan {
    pub freeze: Hash64,
    pub certify: Window,
    pub start: Window,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    History,
    Conflict,
    Inactive,
    Deadline,
    MissingElection,
    MissingQuorum,
    Incomplete,
    Exhausted,
    Unfunded,
    Capacity,
    AlreadyStarted,
    Expired,
}

pub struct Selected<'a> {
    pub stable: Position,
    pub candidate: Position,
    pub block: Hash64,
    pub registration_root: Hash64,
    pub registrations: &'a [Registration],
    pub election: Option<&'a Election>,
    pub certificate: Option<(&'a Accepted, &'a [[u8; 2592]; 4])>,
}

pub struct Capacity {
    pub source: Hash64,
    pub available: Resources,
    pub required: Resources,
    pub remaining: [u64; 3],
    pub opportunities: [u64; 3],
}

impl Capacity {
    fn transferred(&self, c: &Contract, assignment: Hash64) -> Result<Hash64, Stop> {
        if self.source != c.reservations
            || self.required.0.contains(&0)
            || self.available.subtract(self.required).is_none()
            || self.opportunities.contains(&0)
            || self.remaining.iter().zip(self.opportunities).any(|(&have, need)| have < need)
        {
            return Err(Stop::Capacity);
        }
        Ok(hash(b"MISAKA/TB1/succession/transfer/v1", &(self.source, assignment, self.required, self.opportunities)))
    }
}

fn holder_root(keys: &[[u8; 2592]; 4]) -> Result<Hash64, Stop> {
    let keys = keys.each_ref().map(|key| MLDSA87VerificationKey::new(*key));
    Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: &keys, f: 1 }
        .root()
        .map(Hash64::from_bytes)
        .map_err(|_| Stop::History)
}

impl Election {
    pub fn statement(&self, c: &Contract, prior: &State) -> Result<Statement, Stop> {
        let (authority, parent, certification, schedule) = match (self.purpose, prior) {
            (Purpose::Ordinary, State::Pending) => (c.authority, c.transition.predecessor, c.calendar.certification, c.id()),
            (Purpose::Return, State::Preparing(start, plan)) if self.roster.freeze == plan.freeze => {
                (start.assignment, start.assignment, plan.certify, hash(b"MISAKA/TB1/succession/return-plan/v1", &(c.id(), plan)))
            }
            _ => return Err(Stop::Conflict),
        };
        if self.contract != c.id() || self.roster.round != self.purpose.round(c.transition, c.rules, authority) {
            return Err(Stop::History);
        }
        Statement::from_selected(
            c.transition,
            c.rules,
            authority,
            parent,
            self.result,
            &self.roster,
            &self.keys,
            schedule,
            c.reservations,
            certification,
        )
        .map_err(|_| Stop::History)
    }
}
impl Record {
    pub fn initial(c: &Contract) -> Result<Self, Stop> {
        c.validate().map_err(|_| Stop::Inactive)?;
        Ok(Self { key: c.transition.key(), contract: c.id(), state: State::Pending })
    }

    pub(super) fn check(&self, c: &Contract) -> Result<(), Stop> {
        c.validate().map_err(|_| Stop::Inactive)?;
        if self.key != c.transition.key() || self.contract != c.id() {
            return Err(Stop::Conflict);
        }
        Ok(())
    }

    /// A completed or expired transition can never offer a second route.
    pub fn route(&self, c: &Contract, at: Position, stable: Position) -> Result<Route, Stop> {
        self.check(c)?;
        if !at.reached(stable) || at.edge <= stable.edge || at.blue <= stable.blue {
            return Err(Stop::History);
        }
        match &self.state {
            State::Pending => c.calendar.route(at, stable).ok_or(Stop::Deadline),
            State::Preparing(start, plan)
                if plan.start.contains(at) && stable.reached(start.at) && c.calendar.recovery_term.contains(at) =>
            {
                Ok(Route::ReturnToService)
            }
            State::Expired(..) => Err(Stop::Expired),
            State::Started(..) | State::Returned(..) => Err(Stop::AlreadyStarted),
            _ => Err(Stop::Conflict),
        }
    }

    /// Only authenticated selected data may be supplied. Every seat is
    /// rechecked against its original signed registration and live service lot.
    pub fn start(
        &self,
        c: &Contract,
        selected: Option<Selected<'_>>,
        room: &Capacity,
        mut check_seat: impl FnMut(&Registration) -> Result<CommonDutyKeyBinding, Stop>,
    ) -> Result<Self, Stop> {
        let s = selected.ok_or(Stop::History)?;
        let route = self.route(c, s.candidate, s.stable)?;
        if !populated(&[s.block, s.registration_root]) {
            return Err(Stop::History);
        }
        let draw = s.election.ok_or(Stop::MissingElection)?;
        let purpose = match route {
            Route::Independent => Purpose::Independent,
            Route::ReturnToService => Purpose::Return,
            _ => Purpose::Ordinary,
        };
        if draw.contract != self.contract || draw.purpose != purpose {
            return Err(Stop::Conflict);
        }
        let plan = if route == Route::Independent {
            if s.certificate.is_some() || draw.roster.freeze != c.freeze(purpose).map_err(|_| Stop::History)? {
                return Err(Stop::Conflict);
            }
            None
        } else {
            let expected = draw.statement(c, &self.state)?;
            let (cert, keys) = s.certificate.ok_or(Stop::MissingQuorum)?;
            if !s.stable.reached(cert.at) {
                return Err(Stop::History);
            }
            let original = match self.state {
                State::Pending => c.holder_root,
                State::Preparing(s, _) => s.holder_root,
                _ => return Err(Stop::Conflict),
            };
            if holder_root(keys)? != original {
                return Err(Stop::MissingQuorum);
            }
            cert.verify(&expected, keys).map_err(|_| Stop::MissingQuorum)?;
            Some(expected.id())
        };
        let outcome = draw
            .roster
            .reopen(self.key, &draw.keys, s.registrations, s.registration_root, Some(s.stable))
            .map_err(|_| Stop::History)?;
        match outcome.status {
            Status::Waiting(_) => return Err(Stop::Incomplete),
            Status::Exhausted => return Err(Stop::Exhausted),
            Status::Complete => {}
        }
        let [Some(a), Some(b), Some(d), Some(e)] = outcome.registered else { return Err(Stop::Incomplete) };
        let seats = [a, b, d, e];
        let mut signing = [[0; 2592]; 4];
        for (i, seat) in seats.iter().enumerate() {
            let binding = check_seat(seat)?;
            if binding.network != c.transition.network
                || binding.assignment != draw.binding_id()
                || binding.seat as usize != i
                || binding.operator != seat.seat.operator
                || binding.bond != seat.seat.bond
                || intent::key_id(&intent::binding_keys(&binding)) != seat.keys
            {
                return Err(Stop::History);
            }
            signing[i] = binding.signing_key;
        }
        let holder_root = holder_root(&signing)?;
        let assignment = hash(b"MISAKA/TB1/succession/assignment/v1", &(self.contract, draw.roster.freeze, draw.result, &outcome));
        let reservation = room.transferred(c, assignment)?;
        let start = Start {
            route,
            assignment,
            seats,
            original_ranks: outcome.ranks,
            registration_root: s.registration_root,
            election: draw.result,
            plan,
            block: s.block,
            at: s.candidate,
            reservation,
            holder_root,
        };
        let state = match (&self.state, route) {
            (State::Pending, Route::Independent) => State::Recovering(start),
            (State::Pending, _) => State::Started(start),
            (State::Preparing(previous, plan), Route::ReturnToService) => State::Returned(*previous, *plan, start),
            _ => return Err(Stop::Conflict),
        };
        Ok(Self { state, ..*self })
    }
    /// Fix exactly one fresh normal ROLE. This never creates another Transition.
    pub fn prepare_return(&self, c: &Contract, at: Position, plan: ReturnPlan) -> Result<Self, Stop> {
        self.check(c)?;
        let State::Recovering(start) = self.state else { return Err(Stop::Conflict) };
        if !at.reached(start.at)
            || at.edge <= start.at.edge
            || !c.calendar.recovery_term.contains(at)
            || !inside(&plan.start, &c.calendar.recovery_term)
            || !inside(&plan.certify, &c.calendar.recovery_term)
            || !super::valid(plan.start)
            || !super::valid(plan.certify)
            || !plan.certify.open.reached(at)
            || !plan.start.open.reached(plan.certify.close)
            || !populated(&[plan.freeze])
        {
            return Err(Stop::Deadline);
        }
        Ok(Self { state: State::Preparing(start, plan), ..*self })
    }

    pub fn expire(&self, c: &Contract, stable: Position) -> Result<Self, Stop> {
        self.check(c)?;
        if !c.calendar.recovery_term.expired(stable) {
            return Err(Stop::Deadline);
        }
        let state = match self.state {
            State::Recovering(s) => State::Expired(s, None),
            State::Preparing(s, p) => State::Expired(s, Some(p)),
            _ => return Err(Stop::Conflict),
        };
        Ok(Self { state, ..*self })
    }

    /// Only the new ordinary assignment may receive EXEC or PANEL duties.
    pub fn serving_assignment(&self) -> Option<Hash64> {
        match self.state {
            State::Started(s) | State::Returned(_, _, s) => Some(s.assignment),
            _ => None,
        }
    }
}
