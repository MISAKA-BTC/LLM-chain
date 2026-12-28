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
    use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
    if required.is_empty() || signatures.len() != required.len() {
        return Err(invalid());
    }
    let message = hash(TAG, body)?;
    for ((id, key), approval) in required.iter().zip(signatures) {
        if *id == Hash64::default() || *id != approval.actor {
            return Err(invalid());
        }
        let key = MLDSA87VerificationKey::new(key.as_slice().try_into().map_err(|_| invalid())?);
        let sig = MLDSA87Signature::new(approval.signature.as_slice().try_into().map_err(|_| invalid())?);
        ml_dsa_87::portable::verify(&key, message.as_byte_slice(), TAG, &sig).map_err(|_| invalid())?;
    }
    Ok(())
}

// Resolve signers, storage and verification from selected registration and fee inputs.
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

impl Entry {
    fn push(&mut self, part: Part) -> io::Result<()> {
        let s = &self.start;
        let i = self.parts.len();
        let t = part.accepted;
        let previous = self.parts.last().map_or(self.origin, |p| p.accepted);
        let expected = u64::from(s.bytes).checked_sub(self.stored).ok_or_else(invalid)?.min(u64::from(s.policy.chunk_bytes));
        if self.status != Status::Uploading
            || part.case != s.case
            || part.origin != self.origin
            || !nonzero(&[t.block, part.fee_recipient])
            || part.index as usize != i
            || part.generation != s.generation
            || part.payer != s.payer
            || t.ms < previous.ms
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
            let mut digest = Sha3_512::new().chain_update(b"MISAKA/QF1/paid-split/witness/v1");
            for earlier in &self.parts {
                digest.update(&earlier.data);
            }
            digest.update(&part.data);
            if self.stored + expected != u64::from(s.bytes) || Hash64::from_bytes(digest.finalize().into()) != s.case.digest {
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
    pub fn open(&mut self, start: Start, first: Part, f: Funding<'_>) -> io::Result<()> {
        let v = start.case.violation;
        let now = first.accepted;
        let limits = self.times.limits;
        limits.check()?;
        let window = (if start.economic { self.times.economic } else { self.times.g14 }).ok_or_else(invalid)?;
        let policy = limits.parts;
        let n = start.bytes.div_ceil(policy.chunk_bytes);
        let remaining = start.quote.total()?;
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
                f.ordinary_source,
            ])
            || self.entries.contains_key(&start.case)
            || self.resolved.contains_key(&v)
            || start.slot >= policy.cases_per_claim
            || self.entries.len() as u64 >= limits.cases()?
            || start.bytes < 20
            || start.bytes > policy.witness_bytes
            || n as usize != start.digests.len()
            || start.policy != policy
            || f.quote != &start.quote
            || start.quote.minimum != policy.min_fee_per_part
            || start.quote.delivery.len() != n as usize
            || start.quote.storage < u64::from(start.bytes)
            || start.booked != *f.reservation
            || start.booked.start > now.ms
            || start.booked.end < window.resolve_end
            || start.booked.remaining[8] < remaining
            || f.payer != start.payer
            || f.prover != start.prover
            || f.refund != start.refund
            || f.service_source != start.source
            || f.service_source == f.ordinary_source
            || self.spent.contains(&start.source)
            || remaining != f.service_balance
            || now.ms < self.times.clock
            || now.ms < window.origin.ms
            || now.ms > window.notice_end
            || (now.block == window.origin.block && (now.group, now.order) <= (window.origin.group, window.origin.order))
            || !f.principals.contains_key(&start.payer)
            || !f.principals.contains_key(&start.claimant)
        {
            return Err(invalid());
        }
        let generation = match self.slots.get(&start.slot) {
            None => 1,
            Some(old) if old.released.is_some_and(|b| b != now.block) && now.ms / 1000 > old.first_second => {
                old.generation.checked_add(1).ok_or_else(invalid)?
            }
            _ => return Err(invalid()),
        };
        if generation != start.generation {
            return Err(invalid());
        }
        authorize(&(self.scope, &start), f.principals, f.approved)?;
        let active = self.entries.iter().filter(|(id, _)| !self.releases.contains_key(*id)).map(|(_, e)| &e.start.booked);
        if active.clone().chain(f.carried).any(|b| b.id == start.booked.id) {
            return Err(invalid());
        }
        f.calendar.check(active.chain(f.carried).chain(std::iter::once(&start.booked)))?;
        let upload_end = now
            .ms
            .checked_add(limits.upload_span()?)
            .ok_or_else(invalid)?
            .min(window.resolve_end.checked_sub(JUDGMENT + INCLUSION).ok_or_else(invalid)?);
        let mut entry = Entry {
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
        let s = &entry.start;
        self.times.advance(now.ms)?;
        self.spent.insert(s.source);
        self.slots.insert(s.slot, Slot { generation, first_second: now.ms / 1000, released: None, case: s.case });
        self.entries.insert(s.case, entry);
        Ok(())
    }

    pub fn append(&mut self, part: Part) -> io::Result<()> {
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

    fn release(
        &mut self,
        id: Case,
        now: Position,
        status: Status,
        verdict: Option<(Hash64, Hash64, u64)>,
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<()> {
        let e = self.entries.get_mut(&id).ok_or_else(invalid)?;
        let slot = self.slots.get_mut(&e.start.slot).ok_or_else(invalid)?;
        if slot.case != id
            || slot.released.is_some()
            || slot.generation != e.start.generation
            || self.releases.contains_key(&id)
            || now.block == Hash64::default()
            || now.ms < self.times.clock
        {
            return Err(invalid());
        }
        let fees = e.start.quote.settle(e.remaining, verdict.map_or(0, |v| v.2), e.stored, failed)?;
        let row = Release {
            case: id,
            slot: e.start.slot,
            generation: e.start.generation,
            accepted: now,
            status,
            fees,
            adjudicator: verdict.map(|v| v.1),
            ruling: verdict.map(|v| v.0),
        };
        if let Some((receipt, recipient, units)) = verdict {
            if !nonzero(&[receipt, recipient])
                || units == 0
                || e.status != Status::Ready
                || now.ms > e.window.resolve_end
                || self.resolved.contains_key(&id.violation)
            {
                return Err(invalid());
            }
            self.resolved.insert(id.violation, receipt);
        }
        e.status = status;
        e.remaining = 0;
        slot.released = Some(now.block);
        self.releases.insert(id, row);
        self.times.advance(now.ms)
    }
    pub(super) fn decide(
        &mut self,
        id: Case,
        now: Position,
        refuted: bool,
        receipt: Hash64,
        recipient: Hash64,
        units: u64,
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<()> {
        self.release(id, now, if refuted { Status::Refuted } else { Status::Dismissed }, Some((receipt, recipient, units)), failed)
    }
    // All admitted parts, responses and rulings at this position have
    // already been folded. Missing failure evidence is not an empty list.
    pub fn sweep(&mut self, now: Position, failed: &BTreeMap<Case, BTreeSet<Hash64>>) -> io::Result<()> {
        let mut update = self.clone();
        let mut unresolved = false;
        for (id, e) in &self.entries {
            if self.releases.contains_key(id) {
                continue;
            }
            if e.status == Status::Uploading && e.supply_fault.is_none() && now.ms > e.next_end {
                update.release(*id, now, Status::Abandoned, None, failed.get(id).ok_or_else(invalid)?)?;
            } else if now.ms > e.window.resolve_end {
                unresolved = true;
                if now.ms >= self.times.limits.lock_ms {
                    update.release(*id, now, Status::Inconclusive, None, failed.get(id).ok_or_else(invalid)?)?;
                } else {
                    update.entries.get_mut(id).ok_or_else(invalid)?.status = Status::NoSlashHold;
                }
            }
        }
        update.times.sweep(now.ms, unresolved)?;
        *self = update;
        Ok(())
    }
}
