//! Prospective paid split lifecycle. Callers supply selected native facts,
//! never provider arrival times. Commit the journal with its funding effects.
use super::{
    settlement::{Fees, Quote},
    *,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, BorshSerialize, BorshDeserialize)]
pub struct Violation {
    pub genesis: Hash64,
    pub profile: Hash64,
    pub version: [u8; 8],
    pub claim: Hash64,
    pub original: Hash64,
    pub kind: u8,
    pub position: u32,
    pub layer: u16,
    pub node: u16,
    pub lane: u32,
    pub commitment: Hash64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, BorshSerialize, BorshDeserialize)]
pub struct Case {
    pub violation: Violation,
    pub digest: Hash64,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Start {
    pub case: Case,
    pub claimant: Hash64,
    pub payer: Hash64,
    pub source: Hash64,
    pub refund: Hash64,
    pub prover: Hash64,
    pub slot: u32,
    pub generation: u64,
    pub bytes: u32,
    pub policy: SplitFilingPolicy,
    pub digests: Vec<Hash64>,
    pub quote: Quote,
    pub booked: Booking,
    pub economic: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Approval {
    pub actor: Hash64,
    pub signature: Vec<u8>,
}

pub fn authorize(body: &impl BorshSerialize, required: &BTreeMap<Hash64, Vec<u8>>, signatures: &[Approval]) -> io::Result<()> {
    authorize_grant(body, required, signatures, None)
}

pub(super) fn authorize_grant(
    body: &impl BorshSerialize,
    required: &BTreeMap<Hash64, Vec<u8>>,
    signatures: &[Approval],
    reservation: Option<crate::pq_accounts::auth_limits::rechecks::ReservedGrant>,
) -> io::Result<()> {
    use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
    if required.is_empty() || signatures.len() != required.len() {
        return Err(invalid());
    }
    if let Some(reserved) = reservation {
        reserved.consume(signatures.len())?;
    } else {
        crate::pq_accounts::auth_limits::rechecks::signatures(signatures.len())?;
    }
    let message = hash(TAG, body)?;
    for ((id, key), approval) in required.iter().zip(signatures) {
        if *id == Hash64::default() || *id != approval.actor {
            return Err(invalid());
        }
        let key = MLDSA87VerificationKey::new(key.as_slice().try_into().map_err(|_| invalid())?);
        let sig = MLDSA87Signature::new(approval.signature.as_slice().try_into().map_err(|_| invalid())?);
        misaka_pq_auth::ml87::verify_portable(&key, message.as_byte_slice(), TAG, &sig).map_err(|_| invalid())?;
    }
    Ok(())
}

// Resolve signers, storage and verification from selected registration and fee inputs.
#[derive(Clone, Copy)]
pub struct Funding<'a> {
    pub principals: &'a BTreeMap<Hash64, Vec<u8>>,
    pub approved: &'a [Approval],
    pub service_source: Hash64,
    pub ordinary_source: Hash64,
    pub service_balance: u64,
    pub payer: Hash64,
    pub refund: Hash64,
    pub prover: Hash64,
    pub quote: &'a Quote,
    pub reservation: &'a Booking,
    pub calendar: &'a Calendar,
    pub carried: &'a [Booking],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Status {
    Uploading,
    Ready,
    NoSlashHold,
    Refuted,
    Dismissed,
    Abandoned,
    Inconclusive,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Part {
    pub index: u32,
    pub payer: Hash64,
    pub generation: u64,
    pub case: Case,
    pub origin: Position,
    pub accepted: Position,
    pub fee_recipient: Hash64,
    pub data: Vec<u8>,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Entry {
    pub start: Start,
    pub ordinary_source: Hash64,
    pub origin: Position,
    pub window: Window,
    pub upload_end: u64,
    pub next_end: u64,
    pub status: Status,
    pub stored: u64,
    pub remaining: u64,
    pub parts: Vec<Part>,
    pub supply_fault: Option<Hash64>,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Release {
    pub case: Case,
    pub slot: u32,
    pub generation: u64,
    pub accepted: Position,
    pub status: Status,
    pub fees: Fees,
    pub source: Hash64,
    pub payer: Hash64,
    pub refund: Hash64,
    pub ordinary_source: Hash64,
    pub occupation: u64,
    pub delivery: Vec<(Position, Hash64, u64)>,
    pub measured_units: u64,
    pub failed: BTreeSet<Hash64>,
    pub adjudicator: Option<Hash64>,
    pub ruling: Option<Hash64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Slot {
    pub generation: u64,
    pub first_second: u64,
    pub released: Option<Hash64>,
    pub case: Case,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Book {
    pub scope: Scope,
    pub times: Publications,
    pub slots: BTreeMap<u32, Slot>,
    pub entries: BTreeMap<Case, Entry>,
    pub releases: BTreeMap<Case, Release>,
    pub resolved: BTreeMap<Violation, Hash64>,
    pub spent: BTreeSet<Hash64>,
}

/// Read-only limit for a single Court report. The monetary totals and the
/// selected payment audit still cover the entire signed source inventory.
pub const DISPLAYED_FILINGS: usize = 32;

impl Book {
    /// Only a released filing can belong to an older slot generation.
    /// Its original source and provider shares remain attached to the case.
    pub fn latest_generation(&self, id: Case) -> io::Result<u64> {
        let start = &self.entries.get(&id).ok_or_else(invalid)?.start;
        let slot = self.slots.get(&start.slot).ok_or_else(invalid)?;
        let released = self.releases.get(&id).map(|r| r.accepted.block);
        if start.case != id
            || start.generation == 0
            || slot.generation < start.generation
            || (slot.generation == start.generation) != (slot.case == id)
            || slot.case == id && slot.released != released
            || slot.case != id && released.is_none()
        {
            return Err(invalid());
        }
        Ok(slot.generation)
    }

    /// The same stable case order for the selected payment walk and SDK.
    /// Only retired cases may be displaced by a newer active generation.
    pub fn filings_open_first(&self) -> impl Iterator<Item = (&Case, &Entry)> {
        [false, true].into_iter().flat_map(move |released| {
            self.entries.iter().filter(move |(case, _)| self.releases.contains_key(*case) == released)
        })
    }
}

impl Start {
    pub(crate) fn check_original(&self, claim: Hash64, original: Hash64, commitment: Hash64) -> io::Result<()> {
        let v = self.case.violation;
        if !nonzero(&[claim, original, commitment]) || (v.claim, v.original, v.commitment) != (claim, original, commitment) {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn check_service(&self, source: &settlement::Source, ordinary: Hash64, balance: u64) -> io::Result<()> {
        let s = self;
        if source.asset != settlement::Asset::Service
            || source.id != s.source
            || source.owner != s.payer
            || source.refund != s.refund
            || source.id == ordinary
            || ordinary == Hash64::default()
            || source.opening > source.cap
            || source.opening != balance
            || balance != s.quote.total()?
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn checked_chunk<'a>(&self, witness: &'a [u8], until: u64, index: usize) -> io::Result<&'a [u8]> {
        let manifest = self.manifest(until)?;
        if !manifest.witness_matches(witness) || self.digests.len() != manifest.parts as usize {
            return Err(invalid());
        }
        let chunks = witness.chunks(self.policy.chunk_bytes as usize);
        let mut selected = None;
        for (i, (chunk, expected)) in chunks.zip(&self.digests).enumerate() {
            if hash(TAG, &chunk)? != *expected {
                return Err(invalid());
            }
            if i == index {
                selected = Some(chunk);
            }
        }
        selected.ok_or_else(invalid)
    }

    pub(crate) fn manifest(&self, hard_until: u64) -> io::Result<crate::palw_tb1::split_filing::Manifest> {
        let v = self.case.violation;
        if v.kind != crate::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation::TirLane.code() || !self.policy.valid() {
            return Err(invalid());
        }
        Ok(crate::palw_tb1::split_filing::Manifest {
            claim: v.claim,
            original: v.original,
            digest: self.case.digest,
            bytes: self.bytes,
            parts: self.bytes.div_ceil(self.policy.chunk_bytes),
            relation: v.kind,
            position: v.position,
            layer: v.layer,
            node: v.node,
            lane: v.lane,
            hard_until,
            payer: self.payer,
            min_fee: self.policy.min_fee_per_part,
        })
    }
}

impl Entry {
    // A single opening already has its canonical bytes. For a split
    // opening, own exactly one bounded buffer for this evaluation only.
    // The selected parts and their payment history are never drained.
    fn local_witness(&self, id: Case, manifest: &crate::palw_tb1::split_filing::Manifest)
        -> io::Result<std::borrow::Cow<'_, [u8]>> {
        use std::borrow::Cow;
        let total = manifest.bytes as usize;
        if self.parts.len() != manifest.parts as usize || self.parts.len() != self.start.digests.len() {
            return Err(invalid());
        }
        let mut size = 0usize;
        for (i, p) in self.parts.iter().enumerate() {
            if p.case != id
                || p.index as usize != i
                || p.origin != self.origin
                || p.generation != self.start.generation
                || p.payer != self.start.payer
                || p.data.len() > total.saturating_sub(size)
                || self.start.digests.get(i) != Some(&hash(TAG, &p.data)?)
            {
                return Err(invalid());
            }
            size += p.data.len();
        }
        if size != total { return Err(invalid()); }
        let raw: Cow<'_, [u8]> = if let [part] = self.parts.as_slice() {
            Cow::Borrowed(&part.data)
        } else {
            let mut data = Vec::new();
            data.try_reserve_exact(total).map_err(|_| io::ErrorKind::OutOfMemory)?;
            for part in &self.parts { data.extend_from_slice(&part.data); }
            Cow::Owned(data)
        };
        if !manifest.witness_matches(&raw) { return Err(invalid()); }
        Ok(raw)
    }

    fn push(&mut self, part: Part) -> io::Result<()> {
        let s = &self.start;
        let i = self.parts.len();
        let t = part.accepted;
        let previous = self.parts.last().map_or(self.origin, |p| p.accepted);
        let expected = u64::from(s.bytes).checked_sub(self.stored).ok_or_else(invalid)?.min(u64::from(s.policy.chunk_bytes));
        if self.status != Status::Uploading
            || part.case != s.case
            || part.origin != self.origin
            || (i == 0 && t != self.origin)
            || !nonzero(&[t.block, part.fee_recipient])
            || part.index as usize != i
            || part.generation != s.generation
            || part.payer != s.payer
            || !t.follows(previous)
            || t.ms > self.next_end
            || (previous.block == t.block && i != 0 && (t.group, t.order) <= (previous.group, previous.order))
            || expected == 0
            || part.data.len() as u64 != expected
            || s.digests.get(i) != Some(&hash(TAG, &part.data)?)
        {
            return Err(invalid());
        }
        let remaining = self.remaining.checked_sub(*s.quote.delivery.get(i).ok_or_else(invalid)?).ok_or_else(invalid)?;
        let next = t.ms.checked_add(PROGRESS).ok_or_else(invalid)?.min(self.upload_end);
        let ready = i + 1 == s.digests.len();
        if ready {
            // Reassemble the original HEX64 prefix across chunk boundaries,
            // checking both the signed coordinates and the entire digest.
            let mut digest = crate::palw_tb1::split_filing::WitnessDigest::new();
            for earlier in &self.parts {
                digest.push(&earlier.data);
            }
            digest.push(&part.data);
            if self.stored + expected != u64::from(s.bytes) || !digest.matches(&s.manifest(self.window.resolve_end)?) {
                return Err(invalid());
            }
        }
        self.parts.push(part);
        self.stored += expected;
        self.remaining = remaining;
        self.next_end = next;
        if ready {
            self.status = Status::Ready;
        }
        Ok(())
    }
}

impl Book {
    // The paid writer supplies the real accepted coordinate. An issuer
    // can check the same terms at the parent clock without inventing a
    // future block or claiming that a generation was consumed.
    pub(crate) fn check_open_terms(
        &self,
        start: &Start,
        ordinary: Hash64,
        ms: u64,
        accepted: Option<Position>,
    ) -> io::Result<(Window, u64)> {
        let usage = self.occupancy_before_sweep()?;
        let v = start.case.violation;
        let limits = self.times.limits;
        self.times.check()?;
        let window = (if start.economic { self.times.economic } else { self.times.g14 }).ok_or_else(invalid)?;
        let policy = limits.parts;
        let n = start.bytes.div_ceil(policy.chunk_bytes);
        let remaining = start.quote.total()?;
        start.manifest(window.resolve_end)?;
        if v.version != *TAG
            || (v.genesis, v.profile, v.claim, v.original)
                != (self.scope.genesis, self.scope.profile, self.times.claim, self.times.original)
            || !nonzero(&[
                start.case.digest,
                v.commitment,
                start.payer,
                start.claimant,
                start.prover,
                start.refund,
                start.source,
                start.booked.id,
                ordinary,
            ])
            || self.entries.contains_key(&start.case)
            || self.resolved.contains_key(&v)
            || start.slot >= policy.cases_per_claim
            || usage.unused == 0
            || usage.accepted >= limits.cases()?
            || start.bytes < 20
            || start.bytes > policy.witness_bytes
            || n as usize != start.digests.len()
            || start.policy != policy
            || start.quote.minimum != policy.min_fee_per_part
            || start.quote.delivery.len() != n as usize
            || start.quote.storage < u64::from(start.bytes)
            || start.booked.start > ms
            || start.booked.end < window.resolve_end
            || start.booked.remaining.contains(&0)
            || start.booked.remaining[2] < u64::from(start.bytes)
            || start.booked.remaining[6] < start.quote.verification
            || start.booked.remaining[7] < start.quote.storage
            || start.booked.remaining[8] < remaining
            || start.source == ordinary
            || self.spent.contains(&start.source)
            || self.spent.contains(&ordinary)
            // check_history has already matched every dedicated input
            // to spent. Ordinary inputs survive slot release as well.
            || self.entries.values().any(|e| e.ordinary_source == start.source || e.ordinary_source == ordinary)
            || ms < self.times.clock
            || ms < window.origin.ms
            || ms > window.notice_end
            || accepted.is_some_and(|now| now.ms != ms || !now.follows(window.origin) || now == window.origin)
        {
            return Err(invalid());
        }
        let generation = match self.slots.get(&start.slot) {
            None => 1,
            Some(old) if old.released.is_some_and(|b| accepted.is_none_or(|now| b != now.block)) && ms / 1000 > old.first_second => {
                let receipt = self.checked_release(old.case)?;
                if receipt.slot != start.slot
                    || old.released != Some(receipt.accepted.block)
                    || receipt.generation != old.generation
                    || ms < receipt.accepted.ms
                    || accepted.is_some_and(|now| !now.follows(receipt.accepted))
                {
                    return Err(invalid());
                }
                old.generation.checked_add(1).ok_or_else(invalid)?
            }
            _ => return Err(invalid()),
        };
        if generation != start.generation {
            return Err(invalid());
        }
        Ok((window, remaining))
    }

    pub(crate) fn prepare(&self, start: Start, first: Part, f: Funding<'_>) -> io::Result<Entry> {
        let now = first.accepted;
        let limits = self.times.limits;
        let (window, remaining) = self.check_open_terms(&start, f.ordinary_source, now.ms, Some(now))?;
        if f.quote != &start.quote
            || start.booked != *f.reservation
            || f.payer != start.payer
            || f.prover != start.prover
            || f.refund != start.refund
            || f.service_source != start.source
            || remaining != f.service_balance
            || !f.principals.contains_key(&start.payer)
            || !f.principals.contains_key(&start.claimant)
        {
            return Err(invalid());
        }
        authorize(&(self.scope, &start), f.principals, f.approved)?;
        self.check_capacity(f.calendar, f.carried, Some((&start.booked, now)), false)?;
        let upload_end = now
            .ms
            .checked_add(limits.upload_span()?)
            .ok_or_else(invalid)?
            .min(window.resolve_end.checked_sub(JUDGMENT + INCLUSION).ok_or_else(invalid)?);
        let mut entry = Entry {
            ordinary_source: f.ordinary_source,
            origin: now,
            window,
            upload_end,
            next_end: now.ms,
            status: Status::Uploading,
            stored: 0,
            remaining: remaining.checked_sub(start.quote.occupation()?).ok_or_else(invalid)?,
            parts: Vec::new(),
            supply_fault: None,
            start,
        };
        entry.push(first)?;
        Ok(entry)
    }

    pub fn open(&mut self, start: Start, first: Part, f: Funding<'_>) -> io::Result<()> {
        let entry = self.prepare(start, first, f)?;
        let s = &entry.start;
        let generation = s.generation;
        let now = entry.origin;
        self.times.advance(now.ms)?;
        self.spent.insert(s.source);
        self.slots.insert(s.slot, Slot { generation, first_second: now.ms / 1000, released: None, case: s.case });
        self.entries.insert(s.case, entry);
        Ok(())
    }

    pub fn append(&mut self, part: Part) -> io::Result<()> {
        self.check_unreleased(part.case)?;
        let at = part.accepted.ms;
        let e = self.entries.get_mut(&part.case).ok_or_else(invalid)?;
        if at < self.times.clock
            || self
                .slots
                .get(&e.start.slot)
                .is_none_or(|s| s.generation != part.generation || s.case != part.case || s.released.is_some())
        {
            return Err(invalid());
        }
        e.push(part)?;
        self.times.advance(at)
    }

    // Recompute every accepted debit, including truncated uploads, before
    // authorizing a refund or freeing a generation. A retained byte count
    // or cached next deadline cannot stand in for the signed part sequence.
    pub(crate) fn check_unreleased(&self, id: Case) -> io::Result<()> {
        self.check_prefix(id, false)
    }

    fn check_prefix(&self, id: Case, released: bool) -> io::Result<()> {
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        let s = &e.start;
        let v = id.violation;
        let limits = self.times.limits;
        self.times.check()?;
        let window = (if s.economic { self.times.economic } else { self.times.g14 }).ok_or_else(invalid)?;
        if s.case != id
            || v.version != *TAG
            || (v.genesis, v.profile, v.claim, v.original)
                != (self.scope.genesis, self.scope.profile, self.times.claim, self.times.original)
            || !e.origin.follows(window.origin)
            || e.window != window
            || window != limits.window(window.origin)?
            || !(window.origin.ms..=window.notice_end).contains(&e.origin.ms)
            || e.origin.block == window.origin.block && (e.origin.group, e.origin.order) <= (window.origin.group, window.origin.order)
            || e.parts.is_empty()
            || e.parts.last().is_none_or(|p| p.accepted.ms > self.times.clock)
            || s.generation == 0
            || s.policy != limits.parts
            || s.slot >= limits.parts.cases_per_claim
            || !(20..=s.policy.witness_bytes).contains(&s.bytes)
            || s.bytes.div_ceil(s.policy.chunk_bytes) as usize != s.digests.len()
            || s.digests.len() != s.quote.delivery.len()
            || s.quote.minimum != s.policy.min_fee_per_part
            || s.quote.storage < u64::from(s.bytes)
            || !self.spent.contains(&s.source)
            || self.spent.contains(&e.ordinary_source)
            || e.ordinary_source == Hash64::default()
            || self.releases.contains_key(&id) != released
            || !nonzero(&[s.source, s.payer, s.claimant, s.prover, s.refund, id.digest, v.commitment, s.booked.id])
            || s.booked.start > e.origin.ms
            || s.booked.end < window.resolve_end
            || s.booked.remaining.contains(&0)
            || s.booked.remaining[2] < u64::from(s.bytes)
            || s.booked.remaining[6] < s.quote.verification
            || s.booked.remaining[7] < s.quote.storage
            || s.booked.remaining[8] < s.quote.total()?
            || e.supply_fault == Some(Hash64::default())
            || !released
                && self.slots.get(&s.slot).is_none_or(|slot| {
                    slot.released.is_some()
                        || slot.generation != s.generation
                        || slot.case != id
                        || slot.first_second != e.origin.ms / 1000
                })
        {
            return Err(invalid());
        }
        s.manifest(window.resolve_end)?;
        let mut rebuilt = Entry {
            ordinary_source: e.ordinary_source,
            start: s.clone(),
            origin: e.origin,
            window,
            upload_end: e
                .origin
                .ms
                .checked_add(limits.upload_span()?)
                .ok_or_else(invalid)?
                .min(window.resolve_end.checked_sub(JUDGMENT + INCLUSION).ok_or_else(invalid)?),
            next_end: e.origin.ms,
            status: Status::Uploading,
            stored: 0,
            remaining: s.quote.total()?.checked_sub(s.quote.occupation()?).ok_or_else(invalid)?,
            parts: vec![],
            supply_fault: e.supply_fault,
        };
        for part in &e.parts {
            rebuilt.push(part.clone())?;
        }
        if released {
            // Only these two fields are replaced by release(). In
            // particular neither progress deadline is a trusted cache.
            rebuilt.status = e.status;
            rebuilt.remaining = 0;
        } else if e.status == Status::NoSlashHold
            && self.times.clock > window.resolve_end
            && (rebuilt.status == Status::Ready || e.supply_fault.is_some())
        {
            rebuilt.status = Status::NoSlashHold;
        }
        if &rebuilt != e {
            return Err(invalid());
        }
        Ok(())
    }

    fn prepare_release(
        &self,
        id: Case,
        now: Position,
        status: Status,
        verdict: Option<(Hash64, Hash64, u64)>,
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<Release> {
        self.check_unreleased(id)?;
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        let slot = self.slots.get(&e.start.slot).ok_or_else(invalid)?;
        if slot.case != id
            || slot.released.is_some()
            || slot.generation != e.start.generation
            || self.releases.contains_key(&id)
            || e.parts.last().is_none_or(|p| !now.follows(p.accepted))
            || now.ms < self.times.clock
        {
            return Err(invalid());
        }
        let fees = e.start.quote.settle_prefix(e.remaining, e.parts.len(), verdict.map_or(0, |v| v.2), e.stored, failed)?;
        let row = Release {
            case: id,
            slot: e.start.slot,
            generation: e.start.generation,
            accepted: now,
            status,
            fees,
            source: e.start.source,
            payer: e.start.payer,
            refund: e.start.refund,
            ordinary_source: e.ordinary_source,
            occupation: e.start.quote.occupation()?,
            delivery: e.parts.iter().zip(&e.start.quote.delivery).map(|(p, cost)| (p.accepted, p.fee_recipient, *cost)).collect(),
            measured_units: verdict.map_or(0, |v| v.2),
            failed: failed.clone(),
            adjudicator: verdict.map(|v| v.1),
            ruling: verdict.map(|v| v.0),
        };
        row.verify(self.scope, e)?;
        if let Some((receipt, recipient, units)) = verdict {
            if !nonzero(&[receipt, recipient])
                || units == 0
                || e.status != Status::Ready
                || now.ms > e.window.resolve_end
                || self.resolved.contains_key(&id.violation)
            {
                return Err(invalid());
            }
        }
        Ok(row)
    }

    // Only used with rows prepared on this same book, once per occupied
    // slot. No further failure is possible after the first update.
    fn commit_release(&mut self, row: Release) {
        let id = row.case;
        if let Some(receipt) = row.ruling {
            self.resolved.insert(id.violation, receipt);
        }
        let e = self.entries.get_mut(&id).expect("prepared entry");
        e.status = row.status;
        e.remaining = 0;
        self.slots.get_mut(&row.slot).expect("prepared slot").released = Some(row.accepted.block);
        self.releases.insert(id, row);
    }

    fn release(
        &mut self,
        id: Case,
        now: Position,
        status: Status,
        verdict: Option<(Hash64, Hash64, u64)>,
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<()> {
        let row = self.prepare_release(id, now, status, verdict, failed)?;
        self.times.advance(now.ms)?;
        self.commit_release(row);
        Ok(())
    }
    /// Do not let a submitted verdict or a partial prefix determine a
    /// recovery. Reopen the paid registration and run the existing judge.
    pub fn judge_selected(
        &mut self,
        profile: crate::palw_gc2::profile::Gc2Profile,
        state: &crate::palw_state_v2::PalwChainStateV2,
        funding: &Funding<'_>,
        original: &crate::block::Block,
        close: &crate::block::Block,
        id: Case,
        now: Position,
        recipient: Hash64,
        measured_units: u64,
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<()> {
        use crate::{
            palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
            palw_tb1::{qf1_original_carrier::authenticate_certified_original, verify_accepted_body},
        };
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        e.check_native_judgment(now, recipient, failed)?;
        let selected = state.gc2_original_source(self.times.claim)?.ok_or_else(invalid)?;
        let observed = state.gc2_selected_court_v3(self.times.claim)?.ok_or_else(invalid)?;
        let registered = state.gc2_court_registration_v3(observed.reservation)?.ok_or_else(invalid)?;
        // An outside grant cannot be authenticated from an arbitrary map
        // of caller-supplied keys. This selected reader handles only grants
        // signed into the original service schedule.
        let retained = state.gc2_court_escrow_basis_v3(self, id, funding)?;
        if state.last_point().is_none_or(|point| point.block != now.block)
            || state.selected_rate_clock_ms()? != Some(now.ms)
            || observed.reservation != selected.reservation
            || observed.original.block != self.times.original
            || observed.work != selected.subject.work_key
            || observed.missed.is_some() && self.times.economic.is_some()
            || self.times.certified.map(|(id, p)| (id, p.block, p.ms)) != observed.certificate.map(|(p, id)| (id, p.block, p.ms))
            || self.times.g14.is_none_or(|w| observed.g14.is_none_or(|(p, _)| w.origin.ms < p.ms))
        {
            return Err(invalid());
        }
        let v = id.violation;
        if e.status != Status::Ready
            || now.ms > e.window.resolve_end
            || now.ms < self.times.clock
            || e.start.case != id
            || selected.work.protocol_profile != profile.id()
            || selected.work.original_contract != self.scope.contract
            || selected.original_block != self.times.original
            || selected.original_block != v.original
            || selected.subject.original_id != v.claim
            || selected.subject.original_id != self.times.claim
            || selected.work.execution_anchor != close.hash()
            || selected.subject.roots[3] != v.commitment
            || measured_units == 0
            || measured_units > e.start.quote.verification
            || self.resolved.contains_key(&v)
        {
            return Err(invalid());
        }
        verify_accepted_body(original, v.original).map_err(|_| invalid())?;
        verify_accepted_body(close, selected.work.execution_anchor).map_err(|_| invalid())?;
        let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| invalid())?;
        let chain = self.scope.network.as_bytes();
        let (_, reg, _, _) = authenticate_certified_original(&chain, state, source, close, original).map_err(|_| invalid())?;
        let accepted = registration::admit(profile, &reg, close.header.daa_score)?.ok_or_else(invalid)?;
        if accepted != registered
            || accepted.scope != self.scope
            || accepted.limits != self.times.limits
            || accepted.limits.parts != e.start.policy
        {
            return Err(invalid());
        }
        let result = self.measure_selected(state, original, close, id)?.ok_or_else(invalid)?;
        if result.1 != measured_units {
            return Err(invalid());
        }
        // An external recheck may reconstruct an existing selected
        // judgment, never create one from a detached, repriced book.
        self.reopen_judgment(&retained, id, now, recipient, result)
    }

    fn reopen_judgment(
        &mut self,
        retained: &Book,
        id: Case,
        now: Position,
        recipient: Hash64,
        result: (bool, u64),
    ) -> io::Result<()> {
        let original = retained.checked_release(id)?;
        let entry = self.entries.get(&id).ok_or_else(invalid)?;
        let selected = retained.entries.get(&id).ok_or_else(invalid)?;
        let (refuted, units) = result;
        let status = if refuted { Status::Refuted } else { Status::Dismissed };
        if retained.scope != self.scope
            || retained.times.limits != self.times.limits
            || selected.start != entry.start
            || selected.ordinary_source != entry.ordinary_source
            || selected.origin != entry.origin
            || selected.window != entry.window
            || selected.parts != entry.parts
            || selected.supply_fault.is_some()
            || original.status != status
            || original.measured_units != units
            || original.adjudicator != Some(recipient)
            || original.accepted != now
            || !original.failed.is_empty()
        {
            return Err(invalid());
        }
        self.release_measured(id, now, recipient, result, &BTreeSet::new())
    }

    // The selected docket has already authenticated the Start and the
    // service balance. Use the same evaluator as the external recheck.
    // It authenticates the retained Original against its EXEC and class.
    fn measure_selected(
        &self,
        state: &crate::palw_state_v2::PalwChainStateV2,
        original: &crate::block::Block,
        close: &crate::block::Block,
        id: Case,
    ) -> io::Result<Option<(bool, u64)>> {
        use crate::{palw_native_resource_v1::NativeDecodeErrorV1, palw_tb1::split_filing::judge_measured_native_v1};
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        let chain = self.scope.network.as_bytes();
        // Keep the original QF1 DAA field in the codec. The docket checks
        // its separate selected RateClock window before invoking this path.
        let hard = state.qf1_deadlines(id.violation.claim).ok_or_else(invalid)?.hard_until;
        let manifest = e.start.manifest(hard)?;
        let _bytes = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(u64::from(manifest.bytes))
            .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        let raw = e.local_witness(id,&manifest)?;
        match judge_measured_native_v1(&chain, state, original, close, manifest, &raw) {
            Ok(result) => Ok(result),
            Err(NativeDecodeErrorV1::Resource(_)) => Err(io::ErrorKind::WouldBlock.into()),
            Err(NativeDecodeErrorV1::Decode(_)) => Err(invalid()),
        }
    }

    /// Called after the last part has been accepted, before the expiry
    /// sweep. An undecidable disclosure is not a dismissal and earns no
    /// judgment fee. Provider balances still require separate evidence.
    pub(crate) fn judge_completed(
        &mut self,
        state: &crate::palw_state_v2::PalwChainStateV2,
        original: &crate::block::Block,
        close: &crate::block::Block,
        id: Case,
        now: Position,
        parent: Option<(Hash64, u64)>,
    ) -> io::Result<()> {
        self.check_unreleased(id)?;
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        let last = e.parts.last().ok_or_else(invalid)?;
        if e.status != Status::Ready
            || last.accepted.block != now.block
            || last.accepted.ms != now.ms
            || !now.follows(last.accepted)
            || now.ms > e.window.resolve_end
            || !match parent {
                // The normal writer evaluates before C1 and maturity on
                // the exact selected parent. Replay sees the applied child.
                Some((block, ms)) => block != now.block && ms <= now.ms
                    && state.last_point().is_some_and(|p| p.block == block)
                    && state.selected_rate_clock_ms()? == Some(ms),
                None => state.last_point().is_some_and(|p| p.block == now.block)
                    && state.selected_rate_clock_ms()? == Some(now.ms),
            }
            || self.resolved.contains_key(&id.violation)
        {
            return Err(invalid());
        }
        let recipient = last.fee_recipient;
        let Some(result) = self.measure_selected(state, original, close, id)? else { return Ok(()) };
        self.release_measured(id, now, recipient, result, &BTreeSet::new())
    }

    fn release_measured(
        &mut self,
        id: Case,
        now: Position,
        recipient: Hash64,
        (refuted, measured_units): (bool, u64),
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<()> {
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        e.check_native_judgment(now, recipient, failed)?;
        if measured_units == 0 || measured_units > e.start.quote.verification {
            return Err(invalid());
        }
        let receipt = hash(TAG, &(self.scope, id, e.start.generation, now, refuted, recipient, measured_units))?;
        self.release(
            id,
            now,
            if refuted { Status::Refuted } else { Status::Dismissed },
            Some((receipt, recipient, measured_units)),
            failed,
        )
    }

    pub(crate) fn has_selected_refutation(&self) -> io::Result<bool> {
        for (case, release) in &self.releases {
            if release.status == Status::Refuted {
                self.checked_release(*case)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Only acceptance of the timely supply failure can prevent abandonment.
    pub fn record_supply_failure(&mut self, id: Case, at: Position, receipt: Hash64) -> io::Result<()> {
        self.check_unreleased(id)?;
        let e = self.entries.get_mut(&id).ok_or_else(invalid)?;
        if !nonzero(&[receipt, at.block])
            || e.parts.last().is_none_or(|p| !at.follows(p.accepted))
            || at.ms < self.times.clock
            || at.ms > e.window.resolve_end
            || e.supply_fault.is_some()
            || !matches!(e.status, Status::Ready | Status::Uploading)
            || e.status == Status::Uploading && at.ms > e.next_end
        {
            return Err(invalid());
        }
        self.times.advance(at.ms)?;
        e.supply_fault = Some(receipt);
        Ok(())
    }
    // All admitted parts, responses and rulings at this position have
    // already been folded. Missing failure evidence is not an empty list.
    pub fn sweep(&mut self, now: Position, failed: &BTreeMap<Case, BTreeSet<Hash64>>) -> io::Result<()> {
        self.times.check()?;
        if now.block == Hash64::default()
            || now.ms < self.times.clock
            || self.slots.len() > self.times.limits.parts.cases_per_claim as usize
        {
            return Err(invalid());
        }
        // Only the active K slots can expire, even after many generations.
        // Prepare the complete set before charging any fee. Do not clone the
        // body archive or reprice an already closed generation on every tick.
        let mut pending = Vec::new();
        let mut unresolved = false;
        let mut active = 0usize;
        for (&index, slot) in &self.slots {
            let id = slot.case;
            let e = self.entries.get(&id).ok_or_else(invalid)?;
            if e.start.slot != index
                || e.start.generation != slot.generation
                || slot.released != self.releases.get(&id).map(|r| r.accepted.block)
            {
                return Err(invalid());
            }
            if slot.released.is_some() {
                continue;
            }
            active += 1;
            if e.status == Status::Uploading && e.supply_fault.is_none() && now.ms > e.next_end {
                let row = self.prepare_release(id, now, Status::Abandoned, None, failed.get(&id).ok_or_else(invalid)?)?;
                pending.push((id, Some(row)));
            } else if now.ms > e.window.resolve_end {
                unresolved = true;
                if now.ms >= self.times.limits.lock_ms {
                    let row = self.prepare_release(id, now, Status::Inconclusive, None, failed.get(&id).ok_or_else(invalid)?)?;
                    pending.push((id, Some(row)));
                } else {
                    self.check_unreleased(id)?;
                    pending.push((id, None));
                }
            } else {
                self.check_unreleased(id)?;
            }
        }
        if self.entries.len().checked_sub(self.releases.len()) != Some(active) {
            return Err(invalid());
        }
        self.times.sweep(now.ms, unresolved)?;
        for (id, release) in pending {
            if let Some(row) = release {
                self.commit_release(row);
            } else {
                self.entries.get_mut(&id).expect("prepared hold").status = Status::NoSlashHold;
            }
        }
        Ok(())
    }
}

mod capacity;
pub use capacity::Occupancy;
mod charges;
mod credits;
pub use credits::{ServiceCredit, ServiceIds, ServicePurpose, ServiceRecords};
mod deposit;
pub use deposit::DepositAtCut;
mod funding;
pub use funding::DepositHistory;
pub use charges::Charges;
mod history;
pub use history::{UploadRecord, UploadStep};
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{filing_prefix as test_filing_at, prefix as test_filing_prefix, reused_slot as test_reused_slot};
