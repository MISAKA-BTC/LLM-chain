//! Isolated native-owner profile for RFC-0001 §11.5.1. No transaction tag,
//! spend authority, fee permission or activation. The selected-state reader
//! must validate governance, pre-failure enrollment and ancestor membership.
//! These domains cannot be used for the one-step AUTH_RECOVER/V1 payload.

use super::super::isolated_recovery::slh_commitment;
use super::{AccountPolicy, Authority, Change, Error, Hash64, Operation, Pending, Position, Request, Rules, State};
use crate::{SignaturePolicy, verify};
use fips205::slh_dsa_shake_256s as slh;
use kaspa_hashes::blake2b_512_keyed;

pub const CONSENT: &[u8] = b"MISAKA/isolated/owner-window/consent/v1";
pub const CANCEL_POSSESSION: &[u8] = b"MISAKA/isolated/owner-window/cancel-possession/v1";
pub const REQUEST: &[u8] = b"MISAKA/isolated/owner-window/request/v1";
pub const REQUEST_POSSESSION: &[u8] = b"MISAKA/isolated/owner-window/request-possession/v1";
pub const CANCEL: &[u8] = b"MISAKA/isolated/owner-window/cancel/v1";
pub const FINALIZE: &[u8] = b"MISAKA/isolated/owner-window/finalize/v1";
pub const FINAL_POSSESSION: &[u8] = b"MISAKA/isolated/owner-window/final-possession/v1";

type Key = [u8; slh::PK_LEN];

/// The independently generated SLH key in the registered pair is the
/// recovery credential. Cancellation requires a separately held SLH key.
#[derive(Clone, Copy, Debug)]
pub struct Terms {
    pub network: Hash64,
    pub genesis: Hash64,
    pub plan: Hash64,
    pub successor_policy: Hash64,
    pub account: AccountPolicy,
    pub cancellation_key: Key,
    pub wait: u64,
    pub max_lifetime: u64,
}

/// Verified while the original policy is healthy. Recording this result
/// before the freeze and verifying key provenance are host responsibilities.
#[derive(Debug)]
pub struct Enrollment {
    terms: Terms,
    consent: Hash64,
    recovery: Key,
}

// Each field has a fixed width, with big-endian integers and full-length IDs.
fn digest(domain: &[u8], fields: &[&[u8]]) -> Hash64 {
    blake2b_512_keyed(domain, &fields.concat())
}

impl Terms {
    pub fn consent_id(&self) -> Result<Hash64, Error> {
        if self.wait == 0
            || self.wait > self.max_lifetime
            || self.cancellation_key == [0; slh::PK_LEN]
            || [self.network, self.genesis, self.plan, self.successor_policy, self.account.owner, self.account.key_commitment]
                .contains(&Hash64::default())
        {
            return Err(Error::InvalidRules);
        }
        let id = digest(
            CONSENT,
            &[
                self.network.as_byte_slice(),
                self.genesis.as_byte_slice(),
                self.plan.as_byte_slice(),
                self.successor_policy.as_byte_slice(),
                &self.cancellation_key,
                &self.wait.to_be_bytes(),
                &self.max_lifetime.to_be_bytes(),
            ],
        );
        Ok(self.account.operation_message(id))
    }

    pub fn enroll(self, keys: &[u8], both: &[u8], cancellation_possession: &[u8]) -> Result<Enrollment, Error> {
        let consent = self.consent_id()?;
        if !self.account.matches_keys(keys) {
            return Err(Error::Unauthorized);
        }
        let (_, &recovery) = keys.split_last_chunk::<{ slh::PK_LEN }>().ok_or(Error::Unauthorized)?;
        if recovery == [0; slh::PK_LEN]
            || recovery == self.cancellation_key
            || !verify(SignaturePolicy::Both, keys, both, consent.as_byte_slice(), CONSENT)
            || !check(&self.cancellation_key, cancellation_possession, consent, CANCEL_POSSESSION)
        {
            return Err(Error::Unauthorized);
        }
        Ok(Enrollment { terms: self, consent, recovery })
    }
}

impl Enrollment {
    pub fn terms(&self) -> &Terms {
        &self.terms
    }

    pub fn id(&self) -> Hash64 {
        self.consent
    }
}

fn check(key: &Key, sig: &[u8], message: Hash64, domain: &[u8]) -> bool {
    verify(SignaturePolicy::SlhDsaShake256s, key, sig, message.as_byte_slice(), domain)
}

/// Trusted inputs from a single selected prefix, never from the submitted
/// witness. Resolve registered under the current network, plan, owner,
/// generation and approved SLH successor policy before each operation.
#[derive(Clone, Copy, Debug)]
pub struct Selected<'a> {
    pub enrollment: &'a Enrollment,
    pub registered: Option<Hash64>,
    pub current: AccountPolicy,
    pub freeze: Hash64,
    pub activation: Hash64,
    pub crypto_generation: u64,
    pub activation_daa: u64,
    pub frozen: bool,
    pub active: bool,
    pub dependencies_healthy: bool,
    pub recovery_healthy: bool,
    pub cancellation_healthy: bool,
}

#[derive(Clone, Copy)]
pub struct Proof<'a> {
    pub successor: &'a Key,
    pub authorization: &'a [u8],
    pub possession: &'a [u8],
}

#[derive(Clone, Copy)]
pub enum Signed<'a> {
    Request { expires: u64, proof: Proof<'a> },
    Cancel { id: Hash64, accepted: Position, signature: &'a [u8] },
    Finalize { id: Hash64, accepted: Position, proof: Proof<'a> },
}

/// Only the original request position is available to later signers.
/// The block that will carry the cancellation or finalization is unknown.
pub fn settlement(id: Hash64, accepted: Position) -> Hash64 {
    digest(
        b"MISAKA/isolated/owner-window/accepted/v1",
        &[id.as_byte_slice(), accepted.block.as_byte_slice(), &accepted.index.to_be_bytes(), &accepted.daa.to_be_bytes()],
    )
}

impl Selected<'_> {
    fn rules(&self) -> Result<Rules, Error> {
        let terms = &self.enrollment.terms;
        if self.registered != Some(self.enrollment.consent)
            || self.current != terms.account
            || !self.frozen
            || !self.dependencies_healthy
            || self.freeze == self.activation
            || [self.freeze, self.activation].contains(&Hash64::default())
            || self.activation_daa == u64::MAX
        {
            return Err(Error::Unauthorized);
        }
        let binding = digest(
            b"MISAKA/isolated/owner-window/decisions/v1",
            &[
                self.enrollment.consent.as_byte_slice(),
                self.freeze.as_byte_slice(),
                self.activation.as_byte_slice(),
                &self.crypto_generation.to_be_bytes(),
                &self.activation_daa.to_be_bytes(),
            ],
        );
        Ok(Rules { binding, wait: terms.wait, max_lifetime: terms.max_lifetime })
    }

    /// Initialize only once for this frozen generation. Reuse the selected
    /// state (including any pending request) for every later operation.
    pub fn initial(&self, next_nonce: u64) -> Result<State, Error> {
        State::new(self.current, self.rules()?, next_nonce)
    }

    fn matches(&self, state: &State) -> Result<(), Error> {
        if self.rules()? != state.rules() || self.current != state.original() {
            return Err(Error::Stale);
        }
        Ok(())
    }

    /// Prepare the signable request. Timing and order are checked at acceptance.
    pub fn request(&self, state: &State, expires: u64, successor: &Key) -> Result<Request, Error> {
        self.matches(state)?;
        if state.successor().is_some() {
            return Err(Error::Finalized);
        }
        if !self.active
            || !self.recovery_healthy
            || !self.cancellation_healthy
            || *successor == [0; slh::PK_LEN]
            || *successor == self.enrollment.recovery
            || *successor == self.enrollment.terms.cancellation_key
        {
            return Err(Error::Unauthorized);
        }
        let binding = state.rules().binding;
        let generation = state.original().generation;
        let nonce = state.next_nonce();
        let successor_key = slh_commitment(successor);
        let id = digest(
            REQUEST,
            &[
                binding.as_byte_slice(),
                &generation.to_be_bytes(),
                &nonce.to_be_bytes(),
                &expires.to_be_bytes(),
                successor_key.as_byte_slice(),
            ],
        );
        Ok(Request { id, binding, generation, nonce, successor_key, expires })
    }

    /// Validate a candidate before requesting any signatures. The actual
    /// acceptance point still controls the waiting period in apply().
    pub fn request_at(&self, state: &State, daa: u64, expires: u64, successor: &Key) -> Result<Request, Error> {
        if daa < self.activation_daa {
            return Err(Error::TooEarly);
        }
        let candidate = self.request(state, expires, successor)?;
        state.check_request(daa, candidate)?;
        Ok(candidate)
    }

    /// Verify and apply to a staged copy under one authenticated prefix.
    /// Publish with the fee, UTXOs and operation indexes only on success.
    /// An undo record cannot be replayed forward after a change of eligibility.
    pub fn apply(&self, state: &mut State, at: Position, signed: Signed<'_>) -> Result<Change, Error> {
        let change = self.plan(state, at, signed)?;
        change.apply(at, state)?;
        Ok(change)
    }

    fn plan(&self, state: &State, at: Position, signed: Signed<'_>) -> Result<Change, Error> {
        let op = match signed {
            Signed::Request { expires, proof } => Operation::Request(self.request(state, expires, proof.successor)?),
            Signed::Cancel { id, accepted, .. } => Operation::Cancel { id, accepted },
            Signed::Finalize { id, accepted, .. } => Operation::Finalize { id, accepted },
        };
        if !matches!(op, Operation::Request(_)) {
            self.matches(state)?;
        }
        if at.daa < self.activation_daa {
            return Err(Error::TooEarly);
        }
        state.plan(at, op, &Verifier { view: self, signed })
    }
}

struct Verifier<'a> {
    view: &'a Selected<'a>,
    signed: Signed<'a>,
}

impl Verifier<'_> {
    fn pair(&self, proof: Proof<'_>, commitment: Hash64, message: Hash64, credential: &[u8], possession: &[u8]) -> bool {
        self.view.active
            && self.view.cancellation_healthy
            && self.view.recovery_healthy
            && slh_commitment(proof.successor) == commitment
            && check(&self.view.enrollment.recovery, proof.authorization, message, credential)
            && check(proof.successor, proof.possession, message, possession)
    }
}

impl Authority for Verifier<'_> {
    fn request(&self, _: &State, _: Position, request: &Request) -> bool {
        let Signed::Request { proof, .. } = self.signed else { return false };
        self.pair(proof, request.successor_key, request.id, REQUEST, REQUEST_POSSESSION)
    }

    fn cancel(&self, _: &State, _: Position, pending: &Pending) -> bool {
        let Signed::Cancel { signature, .. } = self.signed else { return false };
        // Revoking the recovery credential or deactivating the successor
        // cannot suppress a separately authorized cancellation.
        self.view.cancellation_healthy
            && check(&self.view.enrollment.terms.cancellation_key, signature, settlement(pending.request.id, pending.accepted), CANCEL)
    }

    fn finalize(&self, _: &State, _: Position, pending: &Pending) -> bool {
        let Signed::Finalize { proof, .. } = self.signed else { return false };
        let message = settlement(pending.request.id, pending.accepted);
        self.pair(proof, pending.request.successor_key, message, FINALIZE, FINAL_POSSESSION)
    }
}

#[cfg(test)]
mod tests;
