//! RFC-0006 / RFC-0014: dedicated TB1 carriage on an explicitly versioned
//! new Genesis. These checks give no fork weight, transaction authority,
//! confirmation, payment or activation. The caller supplies the authenticated
//! SecurityParent, its live authority and the native, unconsumed originals.
//! A candidate never supplies its own clock policy, roster or parent state.
use crate::{
    Hash64,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

mod signing;
pub use signing::{CARRIER_DOMAIN, Reservation, SigningAction, SigningRequest, TIME_DOMAIN};
#[cfg(test)]
mod tests;

pub const RULES_DOMAIN: &[u8] = b"MISAKA/TB1/carriage/rules/v1";
pub const VERSION: u16 = 1;
pub const EDGE_VERSION: u16 = 2;
pub const EDGE_MARKET_VERSION: u16 = 3;
pub const PAID_VERSION: u16 = 4;
pub const PAID_MARKET_VERSION: u16 = 5;
pub const RESERVED_MARKET_VERSION: u16 = 6;
const RESERVED_MARKET_DOMAIN: &[u8] = b"MISAKA/TB1/carriage/edge/v1/genesis/65536/history1/stage1/T13-MARKET-1/custody1/paid1/control1";
const PAID_DOMAIN: &[u8] = b"MISAKA/TB1/carriage/edge/v1/genesis/65536/history1/stage1/paid1";
const PAID_MARKET_DOMAIN: &[u8] = b"MISAKA/TB1/carriage/edge/v1/genesis/65536/history1/stage1/T13-MARKET-1/custody1/paid1";
// Separate domains pin the planner, absolute genesis origin, history codec
// and custody contract. Never reinterpret the W11 preimage.
pub const EDGE_DOMAIN: &[u8] = b"MISAKA/TB1/carriage/edge/v1/genesis/65536/history1/stage1";
pub const MARKET_DOMAIN: &[u8] = b"MISAKA/TB1/carriage/edge/v1/genesis/65536/history1/stage1/T13-MARKET-1/custody1";
pub const SEATS: usize = 4;
pub const QUORUM: usize = 3;
pub const PROOF_BYTES: usize = QUORUM * (1 + 8 + MLDSA87_SIGNATURE_LEN) + MLDSA87_SIGNATURE_LEN;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn digest(domain: &[u8], body: &impl BorshSerialize) -> Hash64 {
    let bytes = borsh::to_vec(body).expect("fixed-width TB1 carriage preimage");
    Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(bytes).finalize().into())
}

/// V1 has four independent authenticated operators and three clock votes.
/// One proposal flight, parallel signatures, replies, verification, the
/// producer signature, dissemination and verification must fit in one slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub version: u16,
    pub origin_ms: u64,
    pub interval_ms: u64,
    pub slot_limit: u64,
    pub order: [u8; SEATS],
    pub max_faults: u8,
    pub quorum: u8,
    pub max_skew_ms: u64,
    pub signature_ms: u64,
    pub propagation_ms: u64,
    pub verification_ms: u64,
}

impl Rules {
    pub fn id(&self) -> Hash64 {
        digest(match self.version {
            EDGE_VERSION => EDGE_DOMAIN,
            EDGE_MARKET_VERSION => MARKET_DOMAIN,
            PAID_VERSION => PAID_DOMAIN,
            PAID_MARKET_VERSION => PAID_MARKET_DOMAIN,
            RESERVED_MARKET_VERSION => RESERVED_MARKET_DOMAIN,
            _ => RULES_DOMAIN,
        }, self)
    }

    pub fn per_edge(&self) -> bool {
        matches!(self.version, EDGE_VERSION | EDGE_MARKET_VERSION) || self.paid_transport()
    }

    pub fn reserved_control(&self) -> bool {
        self.version == RESERVED_MARKET_VERSION
    }

    pub fn paid_transport(&self) -> bool {
        matches!(self.version, PAID_VERSION | PAID_MARKET_VERSION | RESERVED_MARKET_VERSION)
    }

    pub fn market_custody(&self) -> bool {
        matches!(self.version, EDGE_MARKET_VERSION | PAID_MARKET_VERSION | RESERVED_MARKET_VERSION)
    }

    pub fn processing_ms(&self) -> io::Result<u64> {
        self.signature_ms
            .checked_mul(2)
            .and_then(|n| n.checked_add(self.propagation_ms.checked_mul(3)?))
            .and_then(|n| n.checked_add(self.verification_ms.checked_mul(2)?))
            .ok_or_else(|| invalid("TB1 carriage latency bound overflow"))
    }

    pub fn validate(&self) -> io::Result<()> {
        let mut seats = self.order;
        seats.sort_unstable();
        let work = self.processing_ms()?;
        if (self.version != VERSION && !self.per_edge())
            || self.origin_ms == 0
            || !matches!(self.interval_ms, 1_000 | 2_000)
            || self.slot_limit == 0
            || self.slot_limit.checked_mul(self.interval_ms).and_then(|n| self.origin_ms.checked_add(n)).is_none()
            || seats != [0, 1, 2, 3]
            || self.max_faults > 1
            || usize::from(self.quorum) != QUORUM
            || self.signature_ms == 0
            || self.propagation_ms == 0
            || self.verification_ms == 0
            || self.max_skew_ms.checked_mul(2).and_then(|n| n.checked_add(work)).is_none_or(|n| n >= self.interval_ms)
        {
            return Err(invalid("invalid or infeasible TB1 carriage rules"));
        }
        Ok(())
    }

    /// Absolute half-open slot. A later slot does not backfill missed turns.
    pub fn slot(&self, timestamp_ms: u64) -> io::Result<u64> {
        self.validate()?;
        timestamp_ms
            .checked_sub(self.origin_ms)
            .map(|elapsed| elapsed / self.interval_ms)
            .filter(|&k| k < self.slot_limit)
            .ok_or_else(|| invalid("timestamp outside TB1 carriage calendar"))
    }

    /// Valid proposal timestamps, including the two clock-error margins.
    pub fn proposal_window(&self, slot: u64) -> io::Result<std::ops::Range<u64>> {
        self.validate()?;
        if slot >= self.slot_limit {
            return Err(invalid("unknown TB1 carriage slot"));
        }
        // validate checked even the exclusive end of the entire calendar.
        let start = self.origin_ms + slot * self.interval_ms;
        Ok(start + self.max_skew_ms..start + self.interval_ms - self.max_skew_ms - self.processing_ms()?)
    }

    pub fn seat(&self, first_slot: u64, slot: u64) -> io::Result<u8> {
        self.validate()?;
        if slot < first_slot || slot >= self.slot_limit {
            return Err(invalid("slot outside TB1 assignment"));
        }
        Ok(self.order[((slot - first_slot) % SEATS as u64) as usize])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Stage {
    Genesis,
    Start,
    Lease,
    Succession,
    Recovery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Purpose {
    Register,
    Start,
    InitialLease,
    Vss,
    JointReady,
    QueueFreeze,
    ExecFreeze,
    PanelFreeze,
    ExecShort,
    PanelShort,
    ExecShare,
    PanelShare,
    ExecCertificate,
    PanelCertificate,
    Handover,
    Recovery,
    NextLease,
    // Append only. Pre-W13 discriminants are part of retained signed proofs.
    PaidJob,
    PaidOriginal,
    PaidFacts,
    PaidG14,
    MinimalSecond,
    PaidSupply,
    PaidFinal,
    PaidOperator,
}

impl Rules {
    pub fn permits(&self, stage: Stage, purpose: Purpose) -> bool {
        stage.permits(purpose)
            || (self.paid_transport() && stage == Stage::Genesis && purpose == Purpose::PaidOperator)
            || (self.paid_transport() && stage == Stage::Lease && matches!(purpose, Purpose::PaidJob | Purpose::PaidOriginal
                | Purpose::PaidFacts | Purpose::PaidG14 | Purpose::MinimalSecond | Purpose::PaidSupply | Purpose::PaidFinal))
    }
}

impl Stage {
    pub fn permits(self, purpose: Purpose) -> bool {
        use Purpose as P;
        match self {
            Self::Genesis => matches!(purpose, P::Register | P::Start),
            Self::Start => purpose == P::InitialLease,
            Self::Lease => matches!(
                purpose,
                P::Vss
                    | P::JointReady
                    | P::QueueFreeze
                    | P::ExecFreeze
                    | P::PanelFreeze
                    | P::ExecShort
                    | P::PanelShort
                    | P::ExecShare
                    | P::PanelShare
                    | P::ExecCertificate
                    | P::PanelCertificate
            ),
            Self::Succession => matches!(purpose, P::Handover | P::NextLease),
            Self::Recovery => matches!(purpose, P::Recovery | P::NextLease),
        }
    }
}

/// last_slot is the selected chain's global consumption frontier, including
/// previous generations. clock_ms is the authenticated absolute RateClock.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct SelectedParent {
    pub network: Hash64,
    pub genesis: Hash64,
    pub rules: Hash64,
    pub block: Hash64,
    pub state_root: Hash64,
    pub clock_ms: u64,
    pub daa: u64,
    pub last_slot: Option<u64>,
}

/// Derived from the selected contract. The first slot is inclusive, the
/// end exclusive. An unavailable operator leaves a hole, never a substitute
/// in the same turn. The contract fixes seat identities before the first slot.
#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Authority {
    pub kind: Stage,
    pub id: Hash64,
    pub term: Hash64,
    pub first_slot: u64,
    pub end_slot: u64,
    pub active_mask: u8,
    pub keys: [[u8; MLDSA87_PUBKEY_LEN]; SEATS],
}

impl Authority {
    pub fn commitment(&self) -> Hash64 {
        digest(b"MISAKA/TB1/carriage/authority/v1", self)
    }

    fn active(&self, seat: u8) -> bool {
        usize::from(seat) < SEATS && self.active_mask & (1 << seat) != 0
    }

    pub fn assigned(&self, rules: &Rules, slot: u64) -> io::Result<u8> {
        let seat = rules.seat(self.first_slot, slot)?;
        if self.id == Hash64::default()
            || self.term == Hash64::default()
            || self.end_slot > rules.slot_limit
            || slot >= self.end_slot
            || self.active_mask >> SEATS != 0
            || self.active_mask.count_ones() < (SEATS as u32 - u32::from(rules.max_faults))
            || !self.active(seat)
            || self.keys.iter().enumerate().any(|(i, k)| *k == [0; MLDSA87_PUBKEY_LEN] || self.keys[..i].contains(k))
        {
            return Err(invalid("unavailable, expired or ambiguous TB1 carriage authority"));
        }
        Ok(seat)
    }
}

/// Hashes bind the canonical native original, its exact fees and capacity
/// reservation. Both deadlines are exclusive. Initial acts have no round.
/// For joint controls the native round reference commits to the pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Original {
    pub purpose: Purpose,
    pub round: Option<Hash64>,
    pub id: Hash64,
    pub fees: Hash64,
    pub reservation: Hash64,
    pub deadline_ms: u64,
    pub deadline_daa: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize)]
pub struct Statement {
    pub slot: u64,
    pub seat: u8,
    pub stamp_ms: u64,
    pub parent: SelectedParent,
    pub authority: Hash64,
    pub original: Original,
}

impl Statement {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/TB1/carriage/statement/v1", self)
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct TimeVote {
    pub seat: u8,
    pub time_ms: u64,
    pub signature: [u8; MLDSA87_SIGNATURE_LEN],
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Proof {
    pub votes: [TimeVote; QUORUM],
    pub signature: [u8; MLDSA87_SIGNATURE_LEN],
}

/// This verifies carriage eligibility only. The owner must separately check
/// the real block's DAA, native deadlines, payment and selected acceptance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Verified(Statement);

impl Verified {
    pub fn statement(&self) -> &Statement {
        &self.0
    }
}

/// Construct one proposal from an independently checked selected view.
/// Stalled parents need no synthetic children. The proposer cannot establish
/// time by this call: only verify() authenticates the three current readings.
pub fn prepare(
    rules: &Rules,
    parent: &SelectedParent,
    authority: &Authority,
    original: &Original,
    stamp_ms: u64,
) -> io::Result<Statement> {
    let slot = rules.slot(stamp_ms)?;
    let seat = authority.assigned(rules, slot)?;
    let zero = Hash64::default();
    if [parent.network, parent.genesis, parent.block, parent.state_root, original.id, original.fees, original.reservation]
        .contains(&zero)
        || parent.rules != rules.id()
        || parent.clock_ms < rules.origin_ms
        || stamp_ms <= parent.clock_ms
        || parent.last_slot.is_some_and(|last| slot <= last)
        || !rules.proposal_window(slot)?.contains(&stamp_ms)
        || !rules.permits(authority.kind, original.purpose)
        || original.round.is_some() != (authority.kind == Stage::Lease)
        || original.round == Some(zero)
        || original.deadline_ms == u64::MAX
        || original.deadline_daa == u64::MAX
        || stamp_ms >= original.deadline_ms
        || parent.daa >= original.deadline_daa
    {
        return Err(invalid("TB1 carriage differs from selected scope, unused slot or original window"));
    }
    Ok(Statement { slot, seat, stamp_ms, parent: *parent, authority: authority.commitment(), original: *original })
}

pub fn verify(
    rules: &Rules,
    parent: &SelectedParent,
    authority: &Authority,
    original: &Original,
    stamp_ms: u64,
    proof: &Proof,
) -> io::Result<Verified> {
    let statement = prepare(rules, parent, authority, original, stamp_ms)?;
    let request = statement.carrier_request(rules, authority, &proof.votes)?;
    request.verify(authority, &proof.signature)?;
    Ok(Verified(statement))
}
