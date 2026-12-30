//! RFC 0001 §11.7.2 AUTH_LIMITS_V1. Resource accounting confers no
//! authorization. Legacy signatures and signed fields are never extended.
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_pq_auth::account::{COMMAND_MAGIC, KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES};
use std::io;

mod activation;
pub(crate) mod rechecks;
pub use rechecks::{with_selected_fold, with_selected_preparation, with_selected_rechecks, with_award_preparation, with_source_preparation, with_history_restore, ReadCost, ReadMark};
mod header;
pub use header::check_header;
pub use rechecks::{recheck_exec_signature, with_schedule_opening_preview};
mod palw;
pub use palw::chunks::ChunkBudget;
pub use palw::manifest_request_shape;
pub use palw::fast_cycle::minimal_review_rechecks;
pub use palw::qf1::{TemplateProbes, TemplateProbes as SupplierProbes};
pub(crate) use palw::qf1::court_approvals;
mod source;
pub use activation::{ScheduleCreationQuote, check_schedule_creation, scheduled};
/// A restored Original keeps its own release, irrespective of the replay tip.
pub(crate) fn original_boundary(genesis: crate::Hash64) -> Option<u64> {
    activation::boundary(genesis)
}
pub(super) use source::PoolWindow;
pub use source::{
    check_legacy_falcon_call, check_metered_call, evm_static, evm_static_at, native_input_shape, native_static, registered_input,
    waiting_evm_units,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub checks: u64,
    pub auth_bytes: u64,
    pub units: u64,
}

const fn usage(checks: u64, auth_bytes: u64, units: u64) -> Usage {
    Usage { checks, auth_bytes, units }
}

const TX: [u64; 3] = misaka_pq_auth::evm::metered::TX;
pub const TX_MAX: Usage = usage(TX[0], TX[1], TX[2]);
pub const BLOCK_MAX: Usage = usage(512, 2_097_152, 2048);
pub const F003_TX_MAX: Usage = usage(misaka_pq_auth::evm::metered::F003_CALLS, TX_MAX.auth_bytes, TX_MAX.units);
pub const F003_BLOCK_MAX: Usage = usage(64, 524_288, BLOCK_MAX.units);
pub use misaka_pq_auth::{MAX_PARALLEL, MAX_SCRATCH, ml87};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "AUTH_LIMITS_V1 shape or capacity")
}

impl Usage {
    pub fn fits(self, limit: Self) -> bool {
        self.checks <= limit.checks && self.auth_bytes <= limit.auth_bytes && self.units <= limit.units
    }
    pub fn add_checked(self, other: Self) -> io::Result<Self> {
        Ok(usage(
            self.checks.checked_add(other.checks).ok_or_else(invalid)?,
            self.auth_bytes.checked_add(other.auth_bytes).ok_or_else(invalid)?,
            self.units.checked_add(other.units).ok_or_else(invalid)?,
        ))
    }
    pub fn times(self, n: u64) -> io::Result<Self> {
        Ok(usage(
            self.checks.checked_mul(n).ok_or_else(invalid)?,
            self.auth_bytes.checked_mul(n).ok_or_else(invalid)?,
            self.units.checked_mul(n).ok_or_else(invalid)?,
        ))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scheme {
    Falcon512,
    MlDsa87,
    SlhShake256s,
}
impl Scheme {
    pub const fn sizes(self) -> (usize, usize) {
        match self {
            Self::Falcon512 => (897, 666),
            Self::MlDsa87 => (2592, 4627),
            Self::SlhShake256s => (64, 29_792),
        }
    }
    pub const fn scratch(self) -> usize {
        match self {
            Self::Falcon512 => 1 << 20,
            Self::MlDsa87 => 2 << 20,
            Self::SlhShake256s => 4 << 20,
        }
    }
    pub const fn cost(self) -> Usage {
        let (pk, sig) = self.sizes();
        usage(
            1,
            (pk + sig) as u64,
            match self {
                Self::Falcon512 => 1,
                Self::MlDsa87 => 4,
                Self::SlhShake256s => 32,
            },
        )
    }
    /// Include malformed internal input even when its scheme's fixed key and
    /// signature are shorter. Used for both diagnostics and signed limits.
    pub fn internal_cost(self, input_bytes: u64) -> Usage {
        let mut cost = self.cost();
        cost.auth_bytes = cost.auth_bytes.max(input_bytes);
        cost
    }
    pub fn static_cost(self, public_bytes: usize, signature_bytes: usize) -> io::Result<Usage> {
        if self.sizes() != (public_bytes, signature_bytes) {
            return Err(invalid());
        }
        Ok(self.cost())
    }
}

pub fn dual() -> Usage {
    // The single authorized two-suite policy has independent keys.
    let ml = Scheme::MlDsa87.cost();
    let slh = Scheme::SlhShake256s.cost();
    usage(2, ml.auth_bytes + slh.auth_bytes, ml.units + slh.units)
}

/// Existing command shapes only. Price referenced keys at their full
/// public lengths even if an implementation already has them cached.
pub fn authority_static(raw: &[u8]) -> io::Result<Usage> {
    const PAIR: usize = KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES;
    if let Some(body) = raw.strip_prefix(COMMAND_MAGIC) {
        if body.len() < 66 || body[65] > 1 {
            return Err(invalid());
        }
        return match body[0] {
            0 if body.len() == 66 + PAIR => Ok(dual()),
            1 if body.len() == 66 + 2 * PAIR => dual().times(2),
            2 if body.len() == 66 + KEY_PAIR_BYTES + 29_792 + PAIR => dual().add_checked(Scheme::SlhShake256s.cost()),
            _ => Err(invalid()),
        };
    }
    if let Some(body) = raw.strip_prefix(misaka_pq_auth::evm::falcon512::BIND) {
        if body.len() != 64 + 8 + 897 + PAIR + 666 {
            return Err(invalid());
        }
        return dual().add_checked(Scheme::Falcon512.cost());
    }
    if let Some(body) = raw.strip_prefix(super::FREEZE_MAGIC) {
        let (_, votes) = body.split_first_chunk::<8>().ok_or_else(invalid)?;
        let rows = votes.chunks_exact(1 + 29_792);
        // All valid freeze rosters have 3f+1 seats with f >= 1. Check the
        // roster-independent floor and canonical seat order without a Vec.
        // The selected parent still determines actual membership and quorum.
        if !rows.remainder().is_empty() || !(3..=64).contains(&rows.len()) {
            return Err(invalid());
        }
        let cost = Scheme::SlhShake256s.cost().times(rows.len() as u64)?;
        let mut previous = None;
        for row in rows {
            if row[0] >= 64 || previous.is_some_and(|seat| seat >= row[0]) {
                return Err(invalid());
            }
            previous = Some(row[0]);
        }
        return Ok(cost);
    }
    Err(invalid())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedFields {
    Static,
    Internal,
    InternalAndF003,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Declaration {
    dynamic: Usage,
    f003: Usage,
}
impl Declaration {
    /// Decode exactly the signed field region of a new contract. The
    /// envelope parser, not its sender, selects the required layout.
    pub fn read(layout: SignedFields, fields: &[u8]) -> io::Result<Self> {
        let (dynamic, f003) = match layout {
            SignedFields::Static if fields.is_empty() => (Usage::default(), Usage::default()),
            SignedFields::Internal if fields.len() == 24 => (Usage::try_from_slice(fields)?, Usage::default()),
            SignedFields::InternalAndF003 if fields.len() == 48 => {
                (Usage::try_from_slice(&fields[..24])?, Usage::try_from_slice(&fields[24..])?)
            }
            _ => return Err(invalid()),
        };
        if !dynamic.fits(TX_MAX) || !f003.fits(dynamic) || !f003.fits(F003_TX_MAX) {
            return Err(invalid());
        }
        Ok(Self { dynamic, f003 })
    }
}

/// Disposable capacity comparison for an optional set of disjoint sources.
/// The inner CALL limit is a subset of the total. These counters confer no
/// permits and cannot replace admission against the signed, ordered body.
#[derive(Clone, Copy, Debug, Default)]
pub struct SourceTotals {
    used: Usage,
    f003: Usage,
}

impl SourceTotals {
    pub fn include(&mut self, source: &Block) -> bool {
        let (Ok(used), Ok(f003)) = (self.used.add_checked(source.used), self.f003.add_checked(source.f003)) else {
            return false;
        };
        if !used.fits(BLOCK_MAX) || !f003.fits(F003_BLOCK_MAX) {
            return false;
        }
        *self = Self { used, f003 };
        true
    }
}

#[derive(Clone, Default, Debug)]
pub struct Block {
    // Paid by the accepting source. Delayed members do not prepare a marker.
    court_source: Option<Usage>,
    // Physical op7 carriers in this accepting prefix, including merged
    // members. No selected rows or signature verdicts cross a retry.
    assignment_votes: std::collections::BTreeMap<misaka_palw_positive_contract::identity::CaseId, u64>,
    // Extra mutable Case checks if this ordered candidate needs the
    // protected-original pass. The ordinary two-pass path pays none.
    assignment_strict: Usage,
    assignment_strict_overflow: bool,
    material_source: Option<Usage>,
    review_source: Option<(Usage, rechecks::minimal::Admission)>,
    award_source: Option<Usage>,
    used: Usage,
    f003: Usage,
}
impl Block {
    /// Called once per transaction or system operation in effective order.
    /// A candidate exceeding either limit cannot advance either counter.
    pub fn reserve(&mut self, statics: Usage, limits: Declaration) -> io::Result<Execution> {
        let tx = statics.add_checked(limits.dynamic)?;
        let next = self.used.add_checked(tx)?;
        let f003 = self.f003.add_checked(limits.f003)?;
        if !tx.fits(TX_MAX) || !next.fits(BLOCK_MAX) || !f003.fits(F003_BLOCK_MAX) {
            return Err(invalid());
        }
        self.used = next;
        self.f003 = f003;
        Ok(Execution { limits, used: Usage::default(), f003: Usage::default(), failed: false })
    }
    pub fn used(&self) -> Usage {
        self.used
    }
}

#[derive(Debug)]
#[must_use = "check the transaction-wide verification result before committing execution"]
pub struct Execution {
    limits: Declaration,
    used: Usage,
    f003: Usage,
    failed: bool,
}
impl Execution {
    /// Call after the original gas charge, before invoking the verifier.
    /// Retain this counter outside the EVM child journal. A failed proof
    /// of authority never refunds checks or releases the block reservation.
    pub fn charge(&mut self, scheme: Scheme, input_bytes: u64, f003: bool) -> io::Result<()> {
        if self.failed {
            return Err(invalid());
        }
        self.failed = true;
        // The outer Falcon signer is never the scheme of a nested
        // F003 call. Mirror the actual dispatcher, including malformed
        // attempts, and retain failure across child checkpoints.
        if f003 && !matches!(scheme, Scheme::MlDsa87 | Scheme::SlhShake256s) {
            return Err(invalid());
        }
        let cost = scheme.internal_cost(input_bytes);
        let used = self.used.add_checked(cost)?;
        let internal = if f003 { self.f003.add_checked(cost)? } else { self.f003 };
        if !used.fits(self.limits.dynamic) || !internal.fits(self.limits.f003) {
            return Err(invalid());
        }
        self.used = used;
        self.f003 = internal;
        self.failed = false;
        Ok(())
    }
    pub fn finish(self) -> io::Result<Usage> {
        if self.failed { Err(invalid()) } else { Ok(self.used) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freeze_requires_distinct_canonical_seats_before_roster_allocation() {
        let certificate = |seats: &[u8]| {
            let mut raw = crate::pq_accounts::FREEZE_MAGIC.to_vec();
            raw.extend_from_slice(&1u64.to_be_bytes());
            for seat in seats {
                raw.push(*seat);
                raw.resize(raw.len() + 29_792, 0);
            }
            raw
        };
        for seats in [&[][..], &[0, 1], &[0, 1, 1], &[2, 1, 0], &[0, 1, 64]] {
            assert!(authority_static(&certificate(seats)).is_err());
        }
        let mut raw = certificate(&[0, 2, 3]);
        assert_eq!(authority_static(&raw).unwrap(), usage(3, 89_568, 96));
        raw.pop();
        assert!(authority_static(&raw).is_err());
    }

    #[test]
    fn three_dual_seats_and_distinct_rotation_approvals_count_each_key() {
        assert_eq!(dual().times(3).unwrap(), usage(6, 111_225, 108));
        let mut payload = COMMAND_MAGIC.to_vec();
        payload.resize(8 + 66 + 2 * (KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES), 0);
        payload[8] = 1;
        assert_eq!(authority_static(&payload).unwrap(), usage(4, 74_150, 72));
        payload.push(0);
        assert!(authority_static(&payload).is_err());
        assert!(Scheme::MlDsa87.static_cost(2591, 4627).is_err());
        assert!(dual().times(u64::MAX).is_err());
    }

    #[test]
    fn all_three_limits_are_inclusive_and_never_return_unused_or_failed_work() {
        for extra in [usage(1, 0, 0), usage(0, 1, 0), usage(0, 0, 1)] {
            let mut b = Block::default();
            assert!(b.reserve(TX_MAX.add_checked(extra).unwrap(), Declaration::default()).is_err());
            assert_eq!(b.used(), Usage::default());
            for _ in 0..16 {
                let d = Declaration::read(SignedFields::Internal, &borsh::to_vec(&TX_MAX).unwrap()).unwrap();
                b.reserve(Usage::default(), d).unwrap().finish().unwrap();
            }
            assert_eq!(b.used(), BLOCK_MAX);
            assert!(b.reserve(extra, Declaration::default()).is_err());
            assert_eq!(b.used(), BLOCK_MAX);
        }
    }

    #[test]
    fn f003_mixed_calls_pay_input_or_fixed_width_and_keep_the_outer_scheme_separate() {
        let outer = Scheme::Falcon512.cost();
        let budget = usage(2, 8192 + 64 + 29_792, 4 + 32);
        let d = Declaration::read(SignedFields::InternalAndF003, &borsh::to_vec(&(budget, budget)).unwrap()).unwrap();
        let mut b = Block::default();
        let mut good = b.reserve(outer, d).unwrap();
        good.charge(Scheme::MlDsa87, 8192, true).unwrap();
        good.charge(Scheme::SlhShake256s, 1, true).unwrap();
        assert_eq!(good.finish().unwrap(), budget);
        let mut long = b.reserve(outer, d).unwrap();
        long.charge(Scheme::MlDsa87, 8193, true).unwrap();
        assert!(long.charge(Scheme::SlhShake256s, 1, true).is_err());
        assert!(long.finish().is_err());
        let mut wrong = b.reserve(outer, d).unwrap();
        assert!(wrong.charge(Scheme::Falcon512, 0, true).is_err());
        assert!(wrong.charge(Scheme::MlDsa87, 0, true).is_err());
        assert!(wrong.finish().is_err());
        assert_eq!(b.used(), outer.add_checked(budget).unwrap().times(3).unwrap());
    }

    #[test]
    fn f003_suballocation_is_signed_sticky_and_capped_across_the_block() {
        let use_all = usage(8, 65_536, 32);
        let fields = borsh::to_vec(&(use_all, use_all)).unwrap();
        assert!(Declaration::read(SignedFields::Static, &fields).is_err());
        assert!(Declaration::read(SignedFields::InternalAndF003, &fields[..24]).is_err());
        assert!(Declaration::read(SignedFields::Internal, &fields).is_err());
        let d = Declaration::read(SignedFields::InternalAndF003, &fields).unwrap();
        let mut b = Block::default();
        for _ in 0..8 {
            let mut work = b.reserve(dual(), d).unwrap();
            for _ in 0..8 {
                work.charge(Scheme::MlDsa87, 8192, true).unwrap();
            }
            assert!(work.charge(Scheme::MlDsa87, 0, true).is_err());
            assert!(work.finish().is_err());
        }
        assert!(b.reserve(Usage::default(), d).is_err());
        let mut work = b.reserve(Usage::default(), Declaration::default()).unwrap();
        assert!(work.charge(Scheme::Falcon512, 0, false).is_err());
        assert!(work.finish().is_err());
    }
}
