//! RFC-0009 §15. Never inferred from P2, minimal, a DAA duration or a
//! local wall clock. There is deliberately no shipped activation here.
use crate::{Hash64, palw_tb1::winner_capacity::SplitFilingPolicy};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub mod accepted;
mod material_fees;
pub use material_fees::MaterialFees;
pub mod notice;
pub mod registration;
pub mod settlement;
pub mod upload;

pub const TAG: &[u8; 8] = b"GC2CRT03";
pub const NOTICE: u64 = 21_600_000;
pub const INCLUSION: u64 = 600_000;
pub const JUDGMENT: u64 = 1_800_000;
pub const PROGRESS: u64 = 600_000;
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "GC2CRT03 contract, source, reservation or selected history differs")
}
pub(crate) fn hash(domain: &[u8], value: &impl BorshSerialize) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value)?).finalize().into()))
}
fn nonzero(ids: &[Hash64]) -> bool {
    !ids.contains(&Hash64::default())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Activation {
    pub network: Hash64,
    pub genesis: Hash64,
    pub profile: Hash64,
    pub from_daa: u64,
    pub rules: Hash64,
    pub checkpoint: Hash64,
    pub max_notice_bytes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Position {
    pub block: Hash64,
    pub group: u32,
    pub order: u32,
    pub ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Scope {
    pub network: Hash64,
    pub genesis: Hash64,
    pub profile: Hash64,
    pub job: Hash64,
    pub contract: Hash64,
    pub rules: Hash64,
    pub input: Hash64,
    pub manifest: Hash64,
    pub violations: Hash64,
    pub verifier: Hash64,
    pub reservation: Hash64,
    pub funding: Hash64,
    pub suppliers: Hash64,
    pub failure_plan: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Limits {
    pub exec_ms: u64,
    pub latest_g14_ms: u64,
    pub publication_ms: u64,
    pub lock_ms: u64,
    pub protected_until_ms: u64,
    pub lease_until_ms: u64,
    pub retained_until_ms: u64,
    pub parts: SplitFilingPolicy,
    pub case_receipt_bytes: u64,
    pub live_case_bytes: u64,
    pub body_and_undo_bytes: u64,
    pub reserved_history: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Window {
    pub origin: Position,
    pub notice_end: u64,
    pub resolve_end: u64,
}

impl Limits {
    /// Inclusive custody of the same original. This does not reopen a
    /// publication, filing, response or judgment window.
    pub fn custody_until_ms(self) -> u64 {
        self.protected_until_ms.max(self.lease_until_ms).max(self.retained_until_ms)
    }

    pub(crate) fn past_reservations(self, now: u64, bookings: &[Booking]) -> bool {
        now > self.custody_until_ms() && bookings.iter().all(|b| now > b.end)
    }

    pub fn max_parts(self) -> io::Result<u32> {
        if !self.parts.valid() || self.parts.witness_bytes < 20 {
            return Err(invalid());
        }
        Ok(self.parts.witness_bytes.div_ceil(self.parts.chunk_bytes))
    }
    pub fn upload_span(self) -> io::Result<u64> {
        Ok(3_600_000.max(u64::from(self.max_parts()? - 1).checked_mul(PROGRESS).ok_or_else(invalid)?))
    }
    pub fn cases(self) -> io::Result<u64> {
        let last = self.publication_ms.checked_add(NOTICE).ok_or_else(invalid)? / 1000;
        let seconds = last.checked_sub(self.exec_ms / 1000).and_then(|n| n.checked_add(1)).ok_or_else(invalid)?;
        seconds.checked_mul(u64::from(self.parts.cases_per_claim)).ok_or_else(invalid)
    }
    pub fn history_bytes(self) -> io::Result<u64> {
        // Conservative bound. No body-retention discount without an
        // authenticated release calendar for every interval.
        let n = self.cases()?;
        let k = u64::from(self.parts.cases_per_claim);
        self.case_receipt_bytes
            .checked_add(self.body_and_undo_bytes)
            .and_then(|b| b.checked_mul(n))
            .and_then(|n| n.checked_add(self.live_case_bytes.checked_mul(k)?))
            .ok_or_else(invalid)
    }
    /// An outer rejection bound, never an inferred publication. Callers
    /// still need the original, potentially earlier, case-specific window.
    pub(crate) fn within_outer_bound(self, ms: u64, first_notice: bool) -> io::Result<bool> {
        let latest = self.publication_ms.checked_add(NOTICE).ok_or_else(invalid)?;
        let last = if first_notice {
            latest
        } else {
            latest.checked_add(self.upload_span()?).and_then(|n| n.checked_add(JUDGMENT + INCLUSION)).ok_or_else(invalid)?
        };
        Ok(last < self.lock_ms && (self.exec_ms..=last).contains(&ms))
    }
    pub fn window(self, origin: Position) -> io::Result<Window> {
        if origin.block == Hash64::default() || !(self.exec_ms..=self.publication_ms).contains(&origin.ms) {
            return Err(invalid());
        }
        let notice_end = origin.ms.checked_add(NOTICE).ok_or_else(invalid)?;
        let resolve_end =
            notice_end.checked_add(self.upload_span()?).and_then(|n| n.checked_add(JUDGMENT + INCLUSION)).ok_or_else(invalid)?;
        if resolve_end >= self.lock_ms {
            return Err(invalid());
        }
        Ok(Window { origin, notice_end, resolve_end })
    }
    pub fn check(self) -> io::Result<()> {
        let span = self.upload_span()?;
        if self.exec_ms > self.latest_g14_ms
            || self.latest_g14_ms > self.publication_ms
            || self
                .publication_ms
                .checked_add(NOTICE + JUDGMENT + INCLUSION)
                .and_then(|t| t.checked_add(span))
                .is_none_or(|t| t >= self.lock_ms)
            || self.protected_until_ms < self.lock_ms
            || self.lease_until_ms.min(self.retained_until_ms) < self.protected_until_ms
            || self.case_receipt_bytes == 0
            || self.live_case_bytes == 0
            || self.body_and_undo_bytes < u64::from(self.parts.witness_bytes)
            || self.history_bytes()? > self.reserved_history
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Publication {
    pub claim: Hash64,
    pub original: Hash64,
    pub certificate: Hash64,
    pub manifest: Hash64,
    pub lease: Hash64,
    pub supply_start: Position,
    pub accepted: Position,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Failure {
    NotCertified,
    CertifiedUnsettled,
    Inconclusive,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Publications {
    pub limits: Limits,
    pub claim: Hash64,
    pub original: Hash64,
    pub manifest: Hash64,
    pub lease: Hash64,
    pub g14: Option<Window>,
    pub certified: Option<(Hash64, Position)>,
    pub economic: Option<Window>,
    pub failure: Option<Failure>,
    pub clock: u64,
}
impl Position {
    // Across blocks the caller must additionally supply selected ancestry.
    // Block hashes never break ties. Within a block the clock is immutable.
    fn follows(self, previous: Self) -> bool {
        self.block != Hash64::default()
            && self.ms >= previous.ms
            && (self.block != previous.block || self.ms == previous.ms && (self.group, self.order) >= (previous.group, previous.order))
    }
}
impl Publications {
    /// Check a retained or proposed prefix under its own authenticated limits.
    /// This is not evidence that a lease was supplied or its receipt selected.
    pub fn check(&self) -> io::Result<()> {
        self.limits.check()?;
        if !nonzero(&[self.claim, self.original, self.manifest, self.lease]) || self.clock < self.limits.exec_ms {
            return Err(invalid());
        }
        for w in [self.g14, self.economic].into_iter().flatten() {
            if w.origin.ms > self.clock || self.limits.window(w.origin)? != w {
                return Err(invalid());
            }
        }
        if self.g14.is_some_and(|w| w.origin.ms > self.limits.latest_g14_ms)
            || self.certified.is_some_and(|(id, at)| {
                id == Hash64::default()
                    || at.block == Hash64::default()
                    || at.ms < self.limits.exec_ms
                    || at.ms > self.clock
                    || at.ms > self.limits.publication_ms
                    || self.g14.is_some_and(|g| at.block == g.origin.block && !at.follows(g.origin))
            })
            || self.economic.is_some_and(|w| {
                self.g14.is_none_or(|g| !w.origin.follows(g.origin)) || self.certified.is_none_or(|(_, at)| !w.origin.follows(at))
            })
        {
            return Err(invalid());
        }
        let missed = self.clock > self.limits.publication_ms && self.economic.is_none();
        let valid = match self.failure {
            None => !missed,
            Some(Failure::NotCertified) => missed && self.certified.is_none(),
            Some(Failure::CertifiedUnsettled) => missed && self.certified.is_some(),
            Some(Failure::Inconclusive) => self.clock >= self.limits.lock_ms && self.economic.is_some(),
        };
        if !valid {
            return Err(invalid());
        }
        Ok(())
    }
    /// Replay the first supplied evidence under a registered manifest.
    /// This checks ordering and identity. The caller still needs the
    /// selected, authenticated lease and supply-start records.
    pub fn check_receipts(&self, g14: Option<Publication>, economic: Option<Publication>, unresolved: bool) -> io::Result<()> {
        self.check()?;
        // Cross-check both supply receipts too: they are not contained
        // in the derived windows, and may share an accepting block.
        let at = [g14.map(|p| p.accepted), g14.map(|p| p.supply_start), self.certified.map(|p| p.1),
            economic.map(|p| p.accepted), economic.map(|p| p.supply_start)];
        for (i, current) in at.iter().enumerate() {
            if current.is_some_and(|p| at[..i].iter().flatten().any(|old| p.block == old.block && p.ms != old.ms)) {
                return Err(invalid());
            }
        }
        let mut prefix = Self {
            limits: self.limits,
            claim: self.claim,
            original: self.original,
            manifest: self.manifest,
            lease: self.lease,
            g14: None,
            certified: None,
            economic: None,
            failure: None,
            clock: self.limits.exec_ms,
        };
        // C1 attests to the work. It need not wait for a provider to
        // announce supply. Across tied blocks ancestry is checked separately.
        if let Some((id, at)) = self.certified
            && g14.is_none_or(|p| at.ms < p.accepted.ms)
        {
            prefix.certify(id, at)?;
        }
        if let Some(p) = g14 {
            if p.certificate != Hash64::default() {
                return Err(invalid());
            }
            prefix.publish(p)?;
        }
        if let Some((id, at)) = self.certified
            && prefix.certified.is_none()
        {
            prefix.certify(id, at)?;
        }
        if let Some(p) = economic {
            if p.certificate == Hash64::default() {
                return Err(invalid());
            }
            prefix.publish(p)?;
        }
        prefix.sweep(self.clock, unresolved)?;
        if prefix != *self {
            return Err(invalid());
        }
        Ok(())
    }
    fn advance(&mut self, now: u64) -> io::Result<()> {
        if now < self.clock {
            return Err(invalid());
        }
        if now > self.limits.publication_ms && self.economic.is_none() && self.failure.is_none() {
            self.failure = Some(if self.certified.is_some() { Failure::CertifiedUnsettled } else { Failure::NotCertified });
        }
        self.clock = now;
        Ok(())
    }
    pub fn certify(&mut self, certificate: Hash64, at: Position) -> io::Result<()> {
        self.check()?;
        if !nonzero(&[certificate, at.block])
            || self.g14.is_some_and(|g| !at.follows(g.origin))
            || self.certified.is_some()
            || at.ms > self.limits.publication_ms
        {
            return Err(invalid());
        }
        self.advance(at.ms)?;
        self.certified = Some((certificate, at));
        Ok(())
    }
    // Source supplied by the selected publication verifier, never from a
    // relay arrival time. Replaying a receipt cannot replace either clock.
    pub fn publish(&mut self, p: Publication) -> io::Result<()> {
        self.check()?;
        let economic = p.certificate != Hash64::default();
        if (p.claim, p.original, p.manifest, p.lease) != (self.claim, self.original, self.manifest, self.lease)
            || !nonzero(&[p.claim, p.original, p.manifest, p.lease, p.supply_start.block])
            || p.supply_start.ms < self.limits.exec_ms
            || !p.accepted.follows(p.supply_start)
            || (economic
                && (self.economic.is_some()
                    || self.g14.is_none_or(|g| !p.accepted.follows(g.origin))
                    || self.certified.is_none_or(|(id, at)| id != p.certificate || !p.accepted.follows(at))))
            || (!economic
                && (self.g14.is_some()
                    || self.certified.is_some_and(|(_, at)| at.block == p.accepted.block)
                    || p.accepted.ms > self.limits.latest_g14_ms))
        {
            return Err(invalid());
        }
        let w = self.limits.window(p.accepted)?;
        self.advance(p.accepted.ms)?;
        if economic {
            self.economic = Some(w);
        } else {
            self.g14 = Some(w);
        }
        Ok(())
    }
    pub fn sweep(&mut self, now: u64, unresolved: bool) -> io::Result<Option<Failure>> {
        self.check()?;
        self.advance(now)?;
        if now >= self.limits.lock_ms && unresolved && self.failure.is_none() {
            self.failure = Some(Failure::Inconclusive);
        }
        Ok(self.failure)
    }
}

// Simultaneous slots, ingress, bytes, compute, transient, storage,
// verification, retention, fees. The marker/direct Court lane is separate.
pub type Resources = [u64; 9];
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Booking {
    pub id: Hash64,
    pub start: u64,
    pub end: u64,
    pub remaining: Resources,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Calendar {
    pub intervals: Vec<(u64, u64, Resources)>,
    pub total: Resources,
    pub direct: Resources,
}
impl Calendar {
    pub fn check<'a>(&self, rows: impl IntoIterator<Item = &'a Booking>) -> io::Result<()> {
        self.check_rows(rows, false, std::iter::empty())
    }

    /// Compare identities before projecting onto this calendar. Two
    /// different signed spans can have exactly the same intersection.
    pub(crate) fn check_overlap<'a>(&self, rows: impl IntoIterator<Item = &'a Booking>) -> io::Result<()> {
        self.check_rows(rows, true, std::iter::empty())
    }

    pub(crate) fn check_rows<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a Booking>,
        allow_external: bool,
        past_starts: impl Iterator<Item = u64>,
    ) -> io::Result<()> {
        self.remaining_rows(rows, allow_external, past_starts).map(drop)
    }

    // Share identity, inclusive endpoints and checked debits with the
    // prospective issuer. The returned balances grant no new booking.
    fn remaining_rows<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a Booking>,
        allow_external: bool,
        past_starts: impl Iterator<Item = u64>,
    ) -> io::Result<(Resources, Vec<Resources>)> {
        fn debit(free: &mut Resources, used: Resources) -> io::Result<()> {
            for (v, cost) in free.iter_mut().zip(used) {
                *v = v.checked_sub(cost).ok_or_else(invalid)?;
            }
            Ok(())
        }
        if self.intervals.is_empty() || self.direct[0] == 0 || self.direct[6] == 0 || self.direct[8] == 0 {
            return Err(invalid());
        }
        let mut total = self.total;
        debit(&mut total, self.direct)?;
        let mut free = Vec::new();
        let mut last = None;
        for &(a, b, mut resources) in &self.intervals {
            if a > b || last.is_some_and(|t: u64| t.checked_add(1) != Some(a)) {
                return Err(invalid());
            }
            last = Some(b);
            debit(&mut resources, self.direct)?;
            free.push(resources);
        }
        let mut ids = BTreeMap::new();
        for row in rows {
            if let Some(previous) = ids.insert(row.id, row) {
                if previous != row {
                    return Err(invalid());
                }
                continue;
            }
            let low = self.intervals[0].0;
            let high = last.ok_or_else(invalid)?;
            if row.id == Hash64::default() || row.start > row.end || !allow_external && (row.start < low || row.end > high) {
                return Err(invalid());
            }
            if row.end < low || row.start > high {
                continue;
            }
            debit(&mut total, row.remaining)?;
            for ((a, b, _), interval) in self.intervals.iter().zip(&mut free) {
                if row.start <= *b && row.end >= *a {
                    debit(interval, row.remaining)?;
                }
            }
        }
        // A completed generation frees concurrent capacity, not starts
        // already accepted during a signed interval. Keep that debit on
        // the original interval, never on all subsequent intervals.
        for ms in past_starts {
            let i = self.intervals.partition_point(|&(_, end, _)| end < ms);
            if self.intervals.get(i).is_some_and(|&(start, _, _)| start <= ms) {
                total[1] = total[1].checked_sub(1).ok_or_else(invalid)?;
                free[i][1] = free[i][1].checked_sub(1).ok_or_else(invalid)?;
            }
        }
        Ok((total, free))
    }
}

/// A payment-history read of a Claim whose heavy material has been
/// released. It cannot be serialized or applied to another selected state.
pub struct ReleasedPaymentMaterial<'a> {
    pub(crate) state: &'a crate::palw_state_v2::PalwChainStateV2,
    pub(crate) claim: Hash64,
}

/// Selected G14 material charges are native transaction fees already paid.
/// They never enter a split-filing fee quote, a recovery or a new transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialCharge {
    pub block: Hash64,
    pub daa: u64,
    pub ms: u64,
    pub response: bool,
    pub reference: bool,
    pub input: crate::tx::TransactionOutpoint,
    pub payer: Hash64,
    pub amount: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialDuty {
    pub offence: Hash64,
    pub bond: crate::palw_state_v2::PalwBondKeyV2,
    pub lot: u64,
    pub requested: crate::palw_state_v2::CourtPointV3,
    /// The original per-coordinate native DAA bound. Independent of the
    /// publication and lock cutoffs on the selected millisecond clock.
    pub deadline_exclusive_daa: u64,
    pub reply: Option<crate::palw_state_v2::CourtPointV3>,
    pub inconclusive: Option<crate::palw_state_v2::CourtPointV3>,
}

/// Native G14SUP02 only. This pair funds responses, never a claimant's
/// upload. An expired pair is retained as history and is not a live grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResponseFunding {
    pub original: [crate::tx::TransactionOutpoint; 2],
    pub current: [crate::tx::TransactionOutpoint; 2],
    pub payer: Hash64,
    pub maximum: u64,
    pub remaining: u64,
    pub supplier_paid: u64,
    pub third_party_paid: u64,
    pub held: bool,
}

/// Rebuilt solely from selected blocks, signed schedules and native debits.
/// Includes fees on the first missed-publication block before its sweep.
/// No dedicated refund, payment or new issuance follows from this record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FailureRecord {
    pub fixed: crate::palw_state_v2::CourtPointV3,
    pub terminal: Failure,
    pub lock: Option<crate::palw_state_v2::CourtPointV3>,
    pub native_fees_at_cut: u64,
    pub native_fees_after_cut: u64,
    /// Unanswered material coordinates plus unresolved split filings on
    /// the original cut, before any subsequent answer or slot reuse.
    pub pending_at_cut: u64,
    pub inconclusive_at_lock: u64,
    pub adverse_after_cut: bool,
}

/// Coordinates share a single transaction when included in one request.
/// Inconclusive supply does not clear independently proven liabilities.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MaterialAccount {
    pub failure: Option<FailureRecord>,
    pub responses: Option<ResponseFunding>,
    pub charges: BTreeMap<Hash64, MaterialCharge>,
    pub duties: BTreeMap<Hash64, MaterialDuty>,
}
impl MaterialAccount {
    pub fn pending(&self) -> bool {
        self.duties.values().any(|d| d.reply.is_none() && d.inconclusive.is_none())
    }
    pub fn paid(&self) -> io::Result<u64> {
        self.charges.values().try_fold(0u64, |sum, p| sum.checked_add(p.amount).ok_or_else(invalid))
    }
}
