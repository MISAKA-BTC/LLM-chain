//! Pure signing and anti-equivocation contract. Custody must serialize
//! read/reserve/sync/sign/retain under key(), across restarts and reorgs.
use super::*;
use crate::{mldsa87_primitives::mldsa87_key_id, palw_tb1::signatures};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;

pub const TIME_DOMAIN: &[u8] = b"MISAKA/TB1/carriage/time/v1";
pub const CARRIER_DOMAIN: &[u8] = b"MISAKA/TB1/carriage/producer/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Reservation {
    key: Hash64,
    statement: Hash64,
    time: Option<Hash64>,
    carrier: Option<Hash64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SigningAction {
    /// Atomically retain this full replacement before the first signing call.
    Persist(Reservation),
    /// No further signing. If the exact signed result is missing, stop.
    ReplayOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SigningRequest {
    key: Hash64,
    authority: Hash64,
    statement: Hash64,
    message: Hash64,
    seat: u8,
    carrier: bool,
}

impl SigningRequest {
    fn new(statement: &Statement, authority: &Authority, seat: u8, carrier: bool, message: Hash64) -> Self {
        let signer = mldsa87_key_id(&authority.keys[usize::from(seat)]);
        // No branch, term, assignment, purpose, timestamp or rule suffix.
        // Switching any of these must still see the previous reservation.
        let key = digest(
            b"MISAKA/TB1/carriage/signing-slot/v1",
            &(statement.parent.network, statement.parent.genesis, statement.slot, signer),
        );
        Self { key, authority: statement.authority, statement: statement.id(), message, seat, carrier }
    }

    pub fn key(&self) -> Hash64 {
        self.key
    }

    pub fn message(&self) -> &[u8] {
        self.message.as_byte_slice()
    }

    pub fn domain(&self) -> &'static [u8] {
        if self.carrier { CARRIER_DOMAIN } else { TIME_DOMAIN }
    }

    pub fn seat(&self) -> u8 {
        self.seat
    }

    /// Called under the signer's exclusive custody lock. None must mean a
    /// confirmed missing record, never failed I/O or unavailable history.
    pub fn reserve(&self, previous: Option<Reservation>) -> io::Result<SigningAction> {
        let mut record = previous.unwrap_or(Reservation { key: self.key, statement: self.statement, time: None, carrier: None });
        if record.key != self.key
            || record.statement != self.statement
            || previous.is_some() && record.time.is_none() && record.carrier.is_none()
        {
            return Err(invalid("conflicting TB1 signer, slot, parent or original"));
        }
        let entry = if self.carrier { &mut record.carrier } else { &mut record.time };
        if let Some(prior) = *entry {
            if prior != self.message {
                return Err(invalid("conflicting TB1 timestamp or quorum"));
            }
            return Ok(SigningAction::ReplayOnly);
        }
        *entry = Some(self.message);
        Ok(SigningAction::Persist(record))
    }

    pub fn verify(&self, authority: &Authority, signature: &[u8]) -> io::Result<()> {
        let key = MLDSA87VerificationKey::new(authority.keys[usize::from(self.seat)]);
        if authority.commitment() != self.authority || !signatures::verify(&key, signature, self.message(), self.domain()) {
            return Err(invalid("invalid TB1 carriage signature or purpose"));
        }
        Ok(())
    }
}

impl Statement {
    fn check(&self, rules: &Rules, authority: &Authority) -> io::Result<()> {
        if *self != prepare(rules, &self.parent, authority, &self.original, self.stamp_ms)? {
            return Err(invalid("different TB1 carriage signing view"));
        }
        Ok(())
    }

    fn vote(&self, rules: &Rules, authority: &Authority, seat: u8, time_ms: u64) -> io::Result<SigningRequest> {
        // The measured time is captured on receipt of this proposal. Allow
        // one propagation leg plus bounded operator skew, never another slot.
        if !authority.active(seat)
            || rules.slot(time_ms)? != self.slot
            || time_ms <= self.parent.clock_ms
            || time_ms >= self.original.deadline_ms
            || time_ms < self.stamp_ms - rules.max_skew_ms
            || time_ms > self.stamp_ms + rules.max_skew_ms + rules.propagation_ms
        {
            return Err(invalid("ineligible or stale TB1 time vote"));
        }
        let message = digest(TIME_DOMAIN, &(self.id(), seat, time_ms));
        Ok(SigningRequest::new(self, authority, seat, false, message))
    }

    pub fn time_request(&self, rules: &Rules, authority: &Authority, seat: u8, time_ms: u64) -> io::Result<SigningRequest> {
        self.check(rules, authority)?;
        self.vote(rules, authority, seat, time_ms)
    }

    /// Authorize the scheduled operator only after checking every vote.
    /// The signature covers the entire ordered quorum, including its bytes.
    pub fn carrier_request(&self, rules: &Rules, authority: &Authority, votes: &[TimeVote; QUORUM]) -> io::Result<SigningRequest> {
        self.check(rules, authority)?;
        if votes.windows(2).any(|pair| pair[0].seat >= pair[1].seat) {
            return Err(invalid("TB1 time votes require three ordered distinct seats"));
        }
        for vote in votes {
            self.vote(rules, authority, vote.seat, vote.time_ms)?.verify(authority, &vote.signature)?;
        }
        let message = digest(CARRIER_DOMAIN, &(self.id(), votes));
        Ok(SigningRequest::new(self, authority, self.seat, true, message))
    }
}
