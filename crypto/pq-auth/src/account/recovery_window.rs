//! RFC-0001 §11.5.1, isolated owner recovery timing. No wire format or activation.
//! The host supplies an authenticated selected-state view and commits a change
//! together with the fee, operation indexes and events. Signing journals stay outside undo.
//! Neither a pending request's absence nor expiration permits a normal spend.

pub mod signed;

use super::AccountPolicy;
use kaspa_hashes::Hash64;

/// Read from the pre-enrolled terms and selected emergency decisions. The
/// binding identifies network, use, owner, plan, independent credentials,
/// freeze, successor policy and the applicable waiting terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub binding: Hash64,
    pub wait: u64,
    pub max_lifetime: u64,
}

/// The host must supply the actual accepting block and ordered operation
/// within it. A DAA value alone cannot identify a fork or an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub block: Hash64,
    pub index: u32,
    pub daa: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: Hash64,
    pub binding: Hash64,
    pub generation: u64,
    pub nonce: u64,
    pub successor_key: Hash64,
    pub expires: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    pub request: Request,
    pub accepted: Position,
    pub earliest: u64,
}

/// Selected-prefix observation only. Expiry is virtual and does not erase
/// the accepting position or release a nonce. The window includes its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Waiting(Pending),
    Eligible(Pending),
    Expired(Pending),
    Cancelled { request: Pending, at: Position },
    Finalized { request: Pending, at: Position, generation: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Request(Request),
    Cancel { id: Hash64, accepted: Position },
    Finalize { id: Hash64, accepted: Position },
}

/// Every check uses the current selected parent and already accepted prefix.
/// Only the signed adapter can create a change outside of tests.
/// No legacy one-step recovery signature authorizes any of these operations.
trait Authority {
    /// Verify prior independent consent, request, active successor and key possession.
    fn request(&self, state: &State, at: Position, request: &Request) -> bool;
    /// Verify the independent cancellation credential and the unspent request.
    fn cancel(&self, state: &State, at: Position, pending: &Pending) -> bool;
    /// Recheck unspent ancestry, original account, independent eligibility,
    /// ACTIVE successor and fresh possession of every successor key.
    fn finalize(&self, state: &State, at: Position, pending: &Pending) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidRules,
    InvalidRequest,
    Busy,
    Window,
    Overflow,
    NoPending,
    TooEarly,
    Unauthorized,
    Stale,
    Finalized,
}

/// This projection covers a single frozen generation. The successor's key
/// is separate from the original two-key commitment and cannot replace it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    original: AccountPolicy,
    rules: Rules,
    next_nonce: u64,
    // Retain the accepting position even after cancellation or finalization.
    // Equal keys and nonces on sibling branches do not share an undo record.
    last: Option<Position>,
    pending: Option<Pending>,
    // Retain the last resolved application for observers and undo. A
    // newly accepted request replaces it. Never use it for authorization.
    resolved: Option<Pending>,
    successor: Option<(u64, Hash64)>,
}

impl State {
    fn new(original: AccountPolicy, rules: Rules, next_nonce: u64) -> Result<Self, Error> {
        if rules.binding == Hash64::default() || rules.wait == 0 || rules.wait > rules.max_lifetime {
            return Err(Error::InvalidRules);
        }
        Ok(Self { original, rules, next_nonce, last: None, pending: None, resolved: None, successor: None })
    }

    pub fn original(&self) -> AccountPolicy {
        self.original
    }

    pub fn rules(&self) -> Rules {
        self.rules
    }

    pub fn next_nonce(&self) -> u64 {
        self.next_nonce
    }

    pub fn successor(&self) -> Option<(u64, Hash64)> {
        self.successor
    }

    /// A successor is spendable only under the independently selected
    /// successor profile. A pending or cancelled request has no such key.
    pub fn finalized_key(&self, key: &[u8; 64]) -> Option<(u64, Position)> {
        let Status::Finalized { request, at, generation } = self.status_at(self.last?.daa).ok()? else { return None };
        if *key == [0; 64] || super::isolated_recovery::slh_commitment(key) != request.request.successor_key {
            return None;
        }
        Some((generation, at))
    }

    /// Replay must retain the actual accepting position. Recompute the window
    /// from that position even for a resolved request: reading a descendant
    /// must not restart the timer or erase a resolution after its deadline.
    fn check_application(&self, p: Pending) -> Result<(), Error> {
        let r = p.request;
        if p.accepted.block == Hash64::default()
            || r.binding != self.rules.binding
            || r.generation != self.original.generation
            || r.nonce.checked_add(1) != Some(self.next_nonce)
            || r.id == Hash64::default()
            || r.successor_key == Hash64::default()
            || p.accepted.daa.checked_add(self.rules.wait) != Some(p.earliest)
            || p.earliest > r.expires
            || r.expires - p.accepted.daa > self.rules.max_lifetime
        {
            return Err(Error::Stale);
        }
        Ok(())
    }

    pub fn status_at(&self, daa: u64) -> Result<Status, Error> {
        if self.last.is_some_and(|last| daa < last.daa) {
            return Err(Error::Stale);
        }
        Ok(match (self.pending, self.resolved, self.last, self.successor) {
            (None, None, None, None) => Status::Idle,
            (Some(p), None, Some(at), None) if p.accepted == at => {
                self.check_application(p)?;
                if daa > p.request.expires {
                    Status::Expired(p)
                } else if daa >= p.earliest {
                    Status::Eligible(p)
                } else {
                    Status::Waiting(p)
                }
            }
            (None, Some(request), Some(at), successor) => {
                self.check_application(request)?;
                let accepted = request.accepted;
                if at.block == Hash64::default()
                    || at.daa < accepted.daa
                    || at.daa > request.request.expires
                    || (at.block == accepted.block && (at.index <= accepted.index || at.daa != accepted.daa))
                {
                    return Err(Error::Stale);
                }
                match successor {
                    None => Status::Cancelled { request, at },
                    Some((generation, key))
                        if key == request.request.successor_key
                            && at.daa >= request.earliest
                            && self.original.generation.checked_add(1) == Some(generation) =>
                    {
                        Status::Finalized { request, at, generation }
                    }
                    _ => return Err(Error::Stale),
                }
            }
            _ => return Err(Error::Stale),
        })
    }

    pub fn pending_at(&self, daa: u64) -> Result<Option<Pending>, Error> {
        match self.status_at(daa)? {
            Status::Waiting(p) | Status::Eligible(p) => Ok(Some(p)),
            _ => Ok(None),
        }
    }

    fn check_request(&self, daa: u64, r: Request) -> Result<u64, Error> {
        if self.successor.is_some() {
            return Err(Error::Finalized);
        }
        if self.pending_at(daa)?.is_some() {
            return Err(Error::Busy);
        }
        if r.binding != self.rules.binding
            || r.generation != self.original.generation
            || r.nonce != self.next_nonce
            || r.id == Hash64::default()
            || r.successor_key == Hash64::default()
        {
            return Err(Error::InvalidRequest);
        }
        let earliest = daa.checked_add(self.rules.wait).ok_or(Error::Overflow)?;
        if r.expires < earliest || r.expires - daa > self.rules.max_lifetime {
            return Err(Error::Window);
        }
        r.generation.checked_add(1).ok_or(Error::Overflow)?;
        r.nonce.checked_add(1).ok_or(Error::Overflow)?;
        Ok(earliest)
    }

    fn plan(&self, at: Position, op: Operation, auth: &impl Authority) -> Result<Change, Error> {
        if self.successor.is_some() {
            return Err(Error::Finalized);
        }
        if at.block == Hash64::default()
            || self.last.is_some_and(|last| last.block == at.block && (last.daa != at.daa || last.index >= at.index))
        {
            return Err(Error::Stale);
        }
        let mut after = *self;
        match op {
            Operation::Request(r) => {
                let earliest = self.check_request(at.daa, r)?;
                after.next_nonce = r.nonce.checked_add(1).ok_or(Error::Overflow)?;
                after.resolved = None;
                if !auth.request(self, at, &r) {
                    return Err(Error::Unauthorized);
                }
                after.pending = Some(Pending { request: r, accepted: at, earliest });
            }
            Operation::Cancel { id, accepted } | Operation::Finalize { id, accepted } => {
                let pending = self.pending_at(at.daa)?.ok_or(Error::NoPending)?;
                let r = pending.request;
                if id != r.id
                    || accepted != pending.accepted
                    || r.generation != self.original.generation
                    || r.binding != self.rules.binding
                    || r.nonce.checked_add(1) != Some(self.next_nonce)
                {
                    return Err(Error::Stale);
                }
                if matches!(op, Operation::Finalize { .. }) {
                    if at.daa < pending.earliest {
                        return Err(Error::TooEarly);
                    }
                    if !auth.finalize(self, at, &pending) {
                        return Err(Error::Unauthorized);
                    }
                    after.successor = Some((r.generation.checked_add(1).ok_or(Error::Overflow)?, r.successor_key));
                } else if !auth.cancel(self, at, &pending) {
                    return Err(Error::Unauthorized);
                }
                after.pending = None;
                after.resolved = Some(pending);
            }
        }
        after.last = Some(at);
        Ok(Change { at, before: *self, after })
    }
}

#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    at: Position,
    before: State,
    after: State,
}

impl Change {
    fn apply(&self, at: Position, current: &mut State) -> Result<(), Error> {
        self.replace(at, current, &self.before, &self.after)
    }

    pub fn undo(&self, at: Position, current: &mut State) -> Result<(), Error> {
        self.replace(at, current, &self.after, &self.before)
    }

    fn replace(&self, at: Position, current: &mut State, expected: &State, replacement: &State) -> Result<(), Error> {
        if at != self.at || current != expected {
            return Err(Error::Stale);
        }
        *current = *replacement;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
