//! RFC-0006 §§9.7–9.8. These objects belong to new contracts only.
//! Never derive a transition from a timer, an RPC report or a local journal.
use super::super::digest;
use crate::{
    Hash64,
    network::NetworkId,
    palw_tb1::common_role::promotion::{Position, Window},
};
use borsh::{BorshDeserialize, BorshSerialize};

pub mod election;
pub mod registration;
pub mod start;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Transition {
    pub network: Hash64,
    pub genesis: Hash64,
    pub predecessor: Hash64,
    pub generation: u64,
}

impl Transition {
    pub fn network_id(id: NetworkId) -> Hash64 {
        hash(b"MISAKA/TB1/succession/network/v1", &id)
    }

    /// Shared across paths, ballots, candidates, forks and contract revisions.
    pub fn key(&self) -> Hash64 {
        hash(b"MISAKA/TB1/succession/once/v1", self)
    }

    pub fn selected(params: &crate::config::params::Params, source: &crate::palw_tb1::common_role::RoleSource) -> Option<Self> {
        Some(Self {
            network: Self::network_id(params.net),
            genesis: params.genesis.hash,
            predecessor: source.plan_id(),
            generation: source.epoch_number().checked_add(1)?,
        })
    }
}

fn hash(domain: &[u8], value: &impl BorshSerialize) -> Hash64 {
    digest(domain, &borsh::to_vec(value).expect("bounded succession record"))
}

fn populated(ids: &[Hash64]) -> bool {
    ids.iter().all(|id| *id != Hash64::default())
}

fn valid(w: Window) -> bool {
    w.open.daa < w.close.daa && w.open.blue < w.close.blue && w.open.edge < w.close.edge
}

/// All bounds come from the original contract, including when certification
/// never occurs. A gap never opens a later route early.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Calendar {
    pub incumbent_until: Position,
    pub certification: Window,
    pub ordinary: Window,
    pub replay: Window,
    pub same_successor: Window,
    pub recovery_registration: Window,
    pub recovery_start: Window,
    pub recovery_term: Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub enum Route {
    Ordinary,
    Replay,
    SameSuccessor,
    Independent,
    ReturnToService,
}

impl Calendar {
    pub fn valid(&self) -> bool {
        let steps = [self.ordinary, self.replay, self.same_successor, self.recovery_registration, self.recovery_start];
        valid(self.certification)
            && self.incumbent_until.reached(self.certification.close)
            && steps.into_iter().all(valid)
            && steps.windows(2).all(|p| p[1].open.reached(p[0].close))
            && self.recovery_registration.open.reached(self.incumbent_until)
            && valid(self.recovery_term)
            && self.recovery_start.open == self.recovery_term.open
            && self.recovery_term.close.reached(self.recovery_start.close)
    }

    pub fn independent_after(&self, stable: Position) -> bool {
        self.valid() && stable.reached(self.incumbent_until) && stable.reached(self.same_successor.close)
    }

    pub fn route(&self, at: Position, stable: Position) -> Option<Route> {
        if !self.valid() || !at.reached(stable) {
            return None;
        }
        if self.ordinary.contains(at) {
            Some(Route::Ordinary)
        } else if self.replay.contains(at) {
            Some(Route::Replay)
        } else if self.same_successor.contains(at) {
            Some(Route::SameSuccessor)
        } else if self.independent_after(stable) && self.recovery_start.contains(at) {
            Some(Route::Independent)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests;

// The signed policy precedes intake. Committing to a candidate root here
// would be circular: the root itself includes each signed application.
impl election::Contract {
    pub fn policy_id(&self) -> Hash64 {
        let mut policy = self.clone();
        policy.ordinary.candidates = Hash64::default();
        policy.independent.candidates = Hash64::default();
        hash(b"MISAKA/TB1/succession/policy/v1", &policy)
    }
}

impl election::ReturnFreeze {
    pub fn policy_id(&self, c: &election::Contract, assignment: Hash64) -> Hash64 {
        let mut policy = self.clone();
        policy.lane.candidates = Hash64::default();
        hash(b"MISAKA/TB1/succession/return-policy/v1", &(c.id(), assignment, policy))
    }
}
