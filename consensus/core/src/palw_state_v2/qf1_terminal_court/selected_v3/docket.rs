//! An authenticated supply announcement or a paid case advances this
//! journal. No provider authority is inferred from a panel vote, quote,
//! ordinary fee, or elapsed local time.
use super::*;
use court::{
    Position, Publication, Publications,
    accepted::{Carrier, Lease, Record},
    upload::{self, Book, Case, Funding, Part, Status},
};
mod disburse;
pub use disburse::CourtPaymentAuditV3;
pub(super) use disburse::check_docket_edges;
mod filing;
mod headroom;
mod issuer;
mod money;
pub(super) use money::ServiceBalance;
#[cfg(test)]
pub(super) use money::derive as service_balances;
mod history;
mod selected;
mod ruling;
pub(in crate::palw_state_v2) use ruling::{PaidCases, PaidRuling, prepare_paid, reporter_for_paid};
mod windows;
pub(super) use history::{snapshot, step};
pub(super) use selected::check_upload_change;
pub(super) use windows::{check_observations, check_update};

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Journal {
    lease: Lease,
    g14: Publication,
    economic: Option<Publication>,
    book: Book,
    accepted: Vec<Carrier>,
    balances: BTreeMap<Hash64, ServiceBalance>,
}

fn principals(
    authority: &court::registration::Release,
    ids: impl IntoIterator<Item = Hash64>,
) -> io::Result<BTreeMap<Hash64, Vec<u8>>> {
    let mut keys = BTreeMap::new();
    for actor in ids {
        let mut found = authority.signer_keys.iter().filter(|(id, _)| *id == actor);
        let (_, pk) = found.next().ok_or_else(invalid)?;
        if found.next().is_some() || actor == Hash64::default() {
            return Err(invalid());
        }
        keys.insert(actor, pk.to_vec());
    }
    Ok(keys)
}

fn publication(c: &Contract, row: &Selected, record: &Carrier, auth: &court::registration::Release) -> io::Result<Publication> {
    let Record::Publish(a, approvals) = &record.record else { return Err(invalid()) };
    let (at, g14) = row.g14.ok_or_else(invalid)?;
    if a.claim != row.claim
        || a.original != row.original.block
        || a.g14 != g14
        || at.ms > record.at.ms
        || record.at.ms > c.limits.publication_ms
        || record.locked.is_some()
    {
        return Err(invalid());
    }
    a.lease.check(c, auth)?;
    let maximum = issuer::check_publication_room(a, auth.context_limit)?;
    if a.economic.is_none() {
        headroom::check_publications(c, a, maximum)?;
    }
    let keys = principals(auth, a.lease.providers.iter().copied())?;
    upload::authorize(&(c.scope, a), &keys, approvals)?;
    let (certificate, supply_start) = match a.economic {
        Some((id, start)) => {
            let (cert, expected) = row.certificate.ok_or_else(invalid)?;
            if id == Hash64::default() || id != expected || cert.ms > record.at.ms {
                return Err(invalid());
            }
            (id, start)
        }
        None => (Hash64::default(), record.at),
    };
    Ok(Publication {
        claim: a.claim,
        original: a.original,
        certificate,
        manifest: a.lease.manifest,
        lease: c.scope.suppliers,
        supply_start,
        accepted: record.at,
    })
}

impl Selected {
    // The certification fold writes after the effective transaction stream.
    // A matching block and timestamp cannot substitute a transaction ordinal.
    pub(super) fn certificate_position(&self) -> Option<(Hash64, Position)> {
        self.certificate.map(|(at, id)| (id, Position { block: at.block, group: u32::MAX, order: u32::MAX, ms: at.ms }))
    }
}

fn terminal_position(block: Hash64, ms: u64) -> Position {
    Position { block, ms, group: u32::MAX, order: u32::MAX }
}

fn judgment_position(at: Position) -> Position {
    terminal_position(at.block, at.ms)
}

impl Journal {
    fn begin(c: &Contract, row: &Selected, record: &Carrier, auth: &court::registration::Release) -> io::Result<Self> {
        let Record::Publish(a, _) = &record.record else { return Err(invalid()) };
        if a.economic.is_some() {
            return Err(invalid());
        }
        let g14 = publication(c, row, record, auth)?;
        let mut times = Publications {
            limits: c.limits,
            claim: row.claim,
            original: row.original.block,
            manifest: c.scope.manifest,
            lease: c.scope.suppliers,
            g14: None,
            economic: None,
            certified: None,
            failure: None,
            clock: c.limits.exec_ms,
        };
        // A prior selected C1 survives a delayed first supplier receipt.
        // A current-block C1 still folds only after the transaction stream.
        if let Some((id, at)) = row.certificate_position()
            && at.block != record.at.block
        {
            times.certify(id, at)?;
        }
        times.publish(g14)?;
        let book = Book {
            scope: c.scope,
            times,
            slots: BTreeMap::new(),
            entries: BTreeMap::new(),
            releases: BTreeMap::new(),
            resolved: BTreeMap::new(),
            spent: BTreeSet::new(),
        };
        Ok(Self { book, g14, economic: None, lease: a.lease.clone(), accepted: vec![record.clone()], balances: BTreeMap::new() })
    }
    fn check_source(&self, c: &Contract, row: &Selected, record: &Carrier, commitment: Hash64) -> io::Result<()> {
        let Record::First(s, ..) = &record.record else { return Err(invalid()) };
        let (id, value) = record.locked.ok_or_else(invalid)?;
        if id != s.source || s.payer != record.actor {
            return Err(invalid());
        }
        self.check_filing(c, row, s, commitment, record.ordinary, value)
    }

    fn check_filing(
        &self,
        c: &Contract,
        row: &Selected,
        s: &upload::Start,
        commitment: Hash64,
        ordinary: Hash64,
        value: u64,
    ) -> io::Result<()> {
        let src = c.sources.iter().find(|r| r.id == s.source).ok_or_else(invalid)?;
        s.check_original(row.claim, row.original.block, commitment)?;
        s.check_service(src, ordinary, value)?;
        self.check_price(src, s)
    }

    fn check_price(&self, src: &court::settlement::Source, s: &upload::Start) -> io::Result<()> {
        let idx = self.lease.quotes.binary_search_by_key(&s.bytes, |r| r.0).map_err(|_| invalid())?;
        if src.currency != self.lease.currency || src.burn != self.lease.burn || self.lease.quotes[idx].1 != s.quote {
            return Err(invalid());
        }
        Ok(())
    }
    fn append(&mut self, c: &Contract, row: &Selected, record: &Carrier, env: &Environment<'_>) -> io::Result<()> {
        let at = record.at;
        match &record.record {
            Record::Publish(a, _) => {
                if self.economic.is_some() || self.lease != a.lease || a.economic.is_none_or(|(_, s)| s != self.g14.supply_start) {
                    return Err(invalid());
                }
                let p = publication(c, row, record, env.authority)?;
                self.book.times.publish(p)?;
                self.economic = Some(p);
            }
            Record::First(s, approvals, data) => {
                self.check_source(c, row, record, env.commitment)?;
                if row.adverse.is_some_and(|(event, _)| event.block != at.block)
                    || env.external.held.iter().any(|b| b.id == s.booked.id)
                {
                    return Err(invalid());
                }
                let keys = principals(env.authority, [s.payer, s.claimant])?;
                let f = Funding {
                    principals: &keys,
                    approved: approvals,
                    service_source: s.source,
                    ordinary_source: record.ordinary,
                    service_balance: record.locked.ok_or_else(invalid)?.1,
                    payer: s.payer,
                    refund: s.refund,
                    prover: s.prover,
                    quote: &s.quote,
                    reservation: &s.booked,
                    calendar: &c.calendar,
                    // The cross-contract projection below already charges
                    // external intervals, including partially overlapping ones.
                    // Book::open checks the entire local signed span.
                    carried: &[],
                };
                let p = Part {
                    index: 0,
                    payer: s.payer,
                    generation: s.generation,
                    case: s.case,
                    origin: at,
                    accepted: at,
                    fee_recipient: record.receiver,
                    data: data.clone(),
                };
                capacity::check_selected_upload(env.route, &self.book, env.external, &[], Some((&s.booked, at)))?;
                self.book.open(s.clone(), p, f)?;
            }
            Record::Next { case, generation, index, origin, data } => {
                if record.locked.is_some() || *index == 0 {
                    return Err(invalid());
                }
                self.book.append(Part {
                    index: *index,
                    payer: record.actor,
                    generation: *generation,
                    case: *case,
                    origin: *origin,
                    accepted: at,
                    fee_recipient: record.receiver,
                    data: data.clone(),
                })?;
            }
        }
        self.accepted.push(record.clone());
        Ok(())
    }
    // The journal can span quiet blocks. A missed publication cut,
    // abandonment sweep or lock must already be present at the parent.
    fn covers(&self, ms: u64) -> bool {
        Self::covered(&self.book, ms)
    }
    fn covered(book: &Book, ms: u64) -> bool {
        book.times.clock <= ms && !Self::due(book, ms)
    }
    fn due(book: &Book, now: u64) -> bool {
        let t = &book.times;
        now > t.limits.publication_ms && t.economic.is_none() && t.failure.is_none()
            || book.slots.values().any(|slot| {
                slot.released.is_none()
                    && book.entries.get(&slot.case).is_none_or(|e| {
                        (e.status == Status::Uploading && e.supply_fault.is_none() && now > e.next_end)
                            || (now > e.window.resolve_end && (e.status != Status::NoSlashHold || now >= t.limits.lock_ms))
                    })
            })
    }
    // Order by the selected position that completed the disclosure, not
    // by case digest or by the order in which a worker finished fetching.
    // Reserving every completion at admission lets all of them run before
    // this block's sweep without reopening a released slot in the same cut.
    fn adjudicate(&mut self, state: &State, row: &Selected, now: Observed, reg: &Registered, parent: Option<(Hash64, u64)>) -> io::Result<()> {
        let mut ready = Vec::new();
        for slot in self.book.slots.values().filter(|s| s.released.is_none()) {
            let e = self.book.entries.get(&slot.case).ok_or_else(invalid)?;
            if e.status != Status::Ready {
                continue;
            }
            let at = e.parts.last().ok_or_else(invalid)?.accepted;
            if at.block == now.block {
                ready.push((at.group, at.order, slot.case));
            }
        }
        if ready.is_empty() {
            return Ok(());
        }
        ready.sort_unstable();
        let limit = state.qf1_deadlines(row.claim).ok_or_else(invalid)?.source_body_bytes;
        let original = origin::retained(state, row.original.block, limit)?;
        let close = origin::retained(state, reg.block, limit)?;
        for (group, order, id) in ready {
            let cut = judgment_position(Position { block: now.block, group, order, ms: now.ms });
            if !self.book.resolved.contains_key(&id.violation) {
                self.book.judge_completed(state, &original, &close, id, cut, parent)?;
            }
        }
        Ok(())
    }
    // The journal keeps a price table for First and two supply receipts
    // separately from the accepted carriers. Window replay alone allows
    // an earlier supply start. Native Publish fixes it to the first
    // acceptance, including when an economic publication follows later.
    // Check both projections before releasing funds or custody.
    fn check_storage_receipts(&self) -> io::Result<()> {
        let first = self.accepted.first().ok_or_else(invalid)?;
        let Record::Publish(a, _) = &first.record else { return Err(invalid()) };
        let economic = self.accepted.iter().find_map(|c| match &c.record {
            Record::Publish(p, _) => p.economic.map(|(id, start)| (id, start, c.at)),
            _ => None,
        });
        if a.economic.is_some()
            || (a.claim, a.original, a.lease.manifest) != (self.g14.claim, self.g14.original, self.g14.manifest)
            || a.lease != self.lease
            || self.g14.accepted != first.at
            || self.g14.supply_start != first.at
            || self.economic.is_some_and(|p| p.supply_start != first.at)
            || self.economic.map(|p| (p.certificate, p.supply_start, p.accepted)) != economic
        {
            return Err(invalid());
        }
        let times = &self.book.times;
        times.check_receipts(Some(self.g14), self.economic, times.failure == Some(Failure::Inconclusive))
    }

    fn finish(&mut self, now: Observed) -> io::Result<()> {
        let cut = terminal_position(now.block, now.ms);
        // Pending provider shares remain exclusively bound and cannot be
        // paid out on missing evidence. This is the gross reserve before
        // any proved non-performance, not a successful delivery receipt.
        let pending = self.book.slots.values().filter(|s| s.released.is_none()).map(|s| (s.case, BTreeSet::new())).collect();
        self.book.sweep(cut, &pending)?;
        self.book.check_snapshot()?;
        self.check_storage_receipts()?;
        self.balances = money::derive(&self.book)?;
        // Before posting any refund, bind this edge's residual custody
        // charges to the signed Publish and the actual First debit. Reuse
        // the selected audit join without reopening retired generations.
        disburse::visit_holds(&self.book, &self.accepted, &self.balances, Some(cut), |_| Ok(()))
    }
}
struct Environment<'a> {
    route: &'a Route,
    authority: &'a court::registration::Release,
    commitment: Hash64,
    external: &'a Carried,
}

fn decode(raw: &[u8]) -> io::Result<Journal> {
    let (width, body) = raw.split_first_chunk::<4>().ok_or_else(invalid)?;
    if u32::from_le_bytes(*width) as usize != body.len() {
        return Err(invalid());
    }
    let _resources = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(body.len() as u64)
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
    let value = borsh::from_slice::<Journal>(body)?;
    if borsh::to_vec(&value)? != body {
        return Err(invalid());
    }
    Ok(value)
}
// Recheck once after all claims have updated, regardless of the order
// in which the native material owner and the Court journals were applied.
pub(super) fn check_consumed(route: &Route, spent: &mut supply::Spent) -> io::Result<()> {
    for (_, raw) in rows(route, DOCKET) {
        spent.check(&decode(raw)?.accepted)?;
    }
    Ok(())
}

// Both a prospective filing and a supplier's new response pair must
// exclude past native fees, dedicated inputs and the First outputs
// consumed in place. Reopen one selected journal at a time, including
// archived claims. The current UTXO lookup remains a separate obligation.
pub(super) fn check_input_history(route: &Route, first: Hash64, second: Option<Hash64>) -> io::Result<()> {
    for (claim, raw) in rows(route, DOCKET) {
        let journal = decode(raw)?;
        if journal.book.times.claim != claim {
            return Err(invalid());
        }
        filing::check_unspent(&journal, first, second)?;
    }
    Ok(())
}

fn read_book(route: &Route, claim: Hash64) -> io::Result<Option<Journal>> {
    route.aux.get(&(TABLE, key(DOCKET, claim))).map(|raw| decode(raw)).transpose()
}
pub(super) fn published(route: &Route, claim: Hash64) -> io::Result<bool> {
    Ok(read_book(route, claim)?.is_some_and(|j| j.economic.is_some()))
}

/// Read the selected journal, including generations that no longer own
/// their slot. A matching disclosure, fee or expiry is not a refutation.
pub(super) fn refuted(route: &Route, claim: Hash64) -> io::Result<bool> {
    let Some(j) = read_book(route, claim)? else { return Ok(false) };
    if j.book.times.claim != claim {
        return Err(invalid());
    }
    j.book.has_selected_refutation()
}

pub(super) fn pending(route: &Route, claim: Hash64) -> io::Result<bool> {
    let Some(j) = read_book(route, claim)? else { return Ok(false) };
    if j.book.times.claim != claim || j.book.entries.len() < j.book.releases.len() {
        return Err(invalid());
    }
    if j.book.entries.len() != j.book.releases.len() {
        return Ok(true);
    }
    // A freed slot is not sufficient for the material owner to unlock.
    // The same edge must have moved every old generation's balance into
    // the signed refund, service credits and separate custody reserves.
    // The early sweep may see a newer response than the mirrored
    // supplier state. Use the selected docket and its own lock witness.
    if j.balances.len() != j.book.entries.len() || j.book.spent.len() != j.book.entries.len() {
        return Err(invalid());
    }
    // A complete upload still unresolved at L can only be discharged on
    // the branch's selected lock edge. The release clock alone also fits
    // another block at that time. Preserve any earlier publication miss
    // and wait for the matching row on reattachment. An abandonment or
    // judgment before L does not require a future lock.
    if j.book.times.failure == Some(Failure::Inconclusive) || j.book.releases.values().any(|r| r.status == Status::Inconclusive) {
        let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
        if row.claim != claim || row.original.block != j.book.times.original {
            return Err(invalid());
        }
        selected::check_dispositions(&j.book, &row)?;
        liability::locked_cases(&row, &j.book)?;
    }
    j.check_storage_receipts()?;
    disburse::visit_holds(&j.book, &j.accepted, &j.balances, None, |_| Ok(()))?;
    // Correctly segregated reserves survive material release. They are
    // neither provider performance nor grounds for a second payer refund.
    Ok(false)
}

/// Each original acceptance consumes an ingress unit even after the
/// simultaneous slot is returned. Equal times can denote distinct starts.
#[derive(Default)]
pub(super) struct Carried {
    pub(super) held: Vec<court::Booking>,
    pub(super) starts: Vec<u64>,
}

pub(super) fn carried(route: &Route, claim: Hash64, cut: Hash64, added: &[Carrier]) -> io::Result<Carried> {
    carried_checked(route, claim, cut, added, |_| false)
}

// Do not let a later registration classify a historical ordinary debit
// as its own dedicated source. Use the same pass as the calendar check,
// including publication-only books and releases from retired slots.
pub(super) fn carried_checked(
    route: &Route,
    claim: Hash64,
    cut: Hash64,
    added: &[Carrier],
    conflicts: impl Fn(Hash64) -> bool,
) -> io::Result<Carried> {
    project_carriers(route, claim, cut, added, &[], conflicts)
}

fn project_carriers(
    route: &Route,
    claim: Hash64,
    cut: Hash64,
    added: &[Carrier],
    prior: &[Carrier],
    conflicts: impl Fn(Hash64) -> bool,
) -> io::Result<Carried> {
    // Trial sees the parent, whereas later selected folds may already
    // see some other claims in this block. Remove only the exact same
    // accepted carrier. A matching booking is not proof of identity.
    let mut pending = BTreeMap::new();
    let mut consumed = BTreeSet::new();
    let mut txs = BTreeSet::new();
    for record in added {
        let retired = record.retired_deposit_source()?;
        if record.at.block != cut
            || !txs.insert(record.tx)
            || pending.insert(record.ordinary, record).is_some()
            || retired.is_some_and(|id| route.aux.contains_key(&(TABLE, key(SOURCE, id))))
            || [Some(record.ordinary), record.locked.map(|v| v.0), retired].into_iter().flatten().any(|id| !consumed.insert(id))
        {
            return Err(invalid());
        }
    }
    // Reopen the opposite direction too: a new filing may follow an
    // older material debit on another claim. Quiet folds have no new
    // inputs of their own. Same-block fees also run through Spent::edge.
    if added.iter().any(|event| event.claim() == claim) {
        supply::check_carried(route, &txs, &consumed)?;
    }
    // Use the actual parent prefix here. During replay the route can
    // already contain this claim's new journal. Never exempt its prefix
    // as a peer mirror, even if the whole record matches.
    let disjoint = |event: &Carrier, retired| {
        !txs.contains(&event.tx)
            && [Some(event.ordinary), event.locked.map(|v| v.0), retired].into_iter().flatten().all(|id| !consumed.contains(&id))
    };
    if !added.is_empty() {
        for event in prior {
            if !disjoint(event, event.retired_deposit_source()?) {
                return Err(invalid());
            }
        }
    }
    let mut held = BTreeMap::new();
    let mut starts = Vec::new();
    for (other, raw) in rows(route, DOCKET) {
        if other == claim {
            continue;
        }
        let j = decode(raw)?;
        if j.book.times.claim != other {
            return Err(invalid());
        }
        for event in &j.accepted {
            let retired = event.retired_deposit_source()?;
            if conflicts(event.ordinary) || retired.is_some_and(&conflicts) {
                return Err(invalid());
            }
            if let Some(new) = pending.remove(&event.ordinary) {
                if event.claim() != other || !new.same_retained(event) {
                    return Err(invalid());
                }
            } else if !disjoint(event, retired) {
                return Err(invalid());
            }
        }
        for (id, e) in &j.book.entries {
            if j.book.releases.get(id).is_some_and(|r| r.accepted.block != cut) {
                starts.push(e.origin.ms);
            } else if held.insert(e.start.booked.id, e.start.booked.clone()).is_some() {
                return Err(invalid());
            }
        }
    }
    for c in pending.into_values().filter(|x| x.claim() != claim) {
        if let Record::First(s, ..) = &c.record
            && held.insert(s.booked.id, s.booked.clone()).is_some()
        {
            return Err(invalid());
        }
    }
    Ok(Carried { held: held.into_values().collect(), starts })
}

enum Pass<'a> {
    Trial(CheckedSelection<'a>),
    Candidate(&'a State, &'a Route),
    Selected(&'a State, &'a Route),
}

fn plan(
    pass: Pass<'_>,
    row: &Selected,
    cut: (Observed, Observed),
    mut journal: Option<Journal>,
    records: &[Carrier],
    commitment: Hash64,
) -> io::Result<Option<(Journal, BTreeMap<Hash64, ServiceBalance>)>> {
    let (parent, now) = cut;
    if !now.follows(parent) || now.block == parent.block {
        return Err(invalid());
    }
    if let Some(before) = &journal {
        // A standalone Book may carry an externally authenticated fault.
        // The native predecessor cannot import that authority, even on
        // an update which otherwise skips an idle journal.
        selected::check_dispositions(&before.book, row)?;
        if !before.covers(parent.ms)
            || before.balances != money::derive(&before.book)?
            || before.accepted.last().is_none_or(|event| event.at.block == now.block)
        {
            return Err(invalid());
        }
    }
    let accepting = matches!(&pass, Pass::Candidate(..)).then_some((parent.block, parent.ms));
    let (selected, route, (r, c)) = match pass {
        Pass::Trial(checked) => {
            if checked.row != *row
                || checked.commitment != commitment
                || Observed::new(checked.state.last_point().ok_or_else(invalid)?, checked.state)? != parent
            {
                return Err(invalid());
            }
            (None, checked.state.kernel_route.as_ref().ok_or_else(invalid)?, (checked.registered, checked.contract))
        }
        Pass::Selected(state, route) | Pass::Candidate(state, route) => (Some(state), route, registration(route, row.reservation)?),
    };
    let auth = court::registration::by_id(c.scope.profile, r.accepted_daa)?.ok_or_else(invalid)?;
    let prior = journal.as_ref().map_or(&[][..], |j| j.accepted.as_slice());
    let carried = project_carriers(route, row.claim, now.block, records, prior, |_| false)?;
    let env = Environment { route, authority: auth, commitment, external: &carried };
    let old_len = journal.as_ref().map(borsh::object_length).transpose()?.unwrap_or(0);
    let mut changed = false;
    let mut last = None;
    for event in records.iter().filter(|x| x.claim() == row.claim) {
        let at = event.at;
        let pos = (at.group, at.order);
        if event.profile != c.scope.profile
            || event.source_daa < auth.activation.from_daa
            || at.block != now.block
            || at.ms != now.ms
            || last.is_some_and(|x| x >= pos)
            || [event.actor, event.ordinary, event.receiver, event.source_block, event.tx].contains(&Hash64::default())
            || read::<Hash64>(route, SOURCE, event.ordinary)?.is_some()
            || read::<u64>(route, ACTIVE, row.reservation)?.is_none()
            || row.original.block == now.block
            || !now.follows(row.original)
        {
            return Err(invalid());
        }
        event.check_native_envelope(auth)?;
        last = Some(pos);
        if let Some(j) = journal.as_mut() {
            j.append(&c, row, event, &env)?;
        } else {
            journal = Some(Journal::begin(&c, row, event, auth)?)
        }
        changed = true;
    }
    let Some(mut next) = journal else { return Ok(None) };
    // C1 is mirrored by the certification fold, not a lifecycle transaction.
    // The terminal cursor is the upper bound for this whole accepting block.
    if let Some((id, position)) = row.certificate_position()
        && next.book.times.certified.is_none()
    {
        if row.certificate != Some((now, id)) {
            return Err(invalid());
        }
        next.book.times.certify(id, position)?;
        changed = true;
    }
    if !changed && !Journal::due(&next.book, now.ms) {
        return Ok(None);
    }
    // Move, do not clone, the prior source census. finish rebuilds the
    // new one from the authenticated book, including archived generations.
    let previous = std::mem::take(&mut next.balances);
    // UTXO admission sees the parent only. It reserves the worst case
    // but cannot claim an outcome. Both replay directions have the child.
    if let Some(state) = selected {
        next.adjudicate(state, row, now, &r, accepting)?;
    }
    next.finish(now)?;
    selected::check_dispositions(&next.book, row)?;
    capacity_for_journal(&c, old_len, &next, &previous)?;
    Ok(Some((next, previous)))
}

/// Reserve the next terminal even when all live slots close in one
/// update. The signed ceiling includes the retained frame and both
/// orientations of the old/new journal delta.
fn capacity_for_journal(c: &Contract, old: usize, j: &Journal, previous: &BTreeMap<Hash64, ServiceBalance>) -> io::Result<()> {
    let frame = u64::try_from(borsh::object_length(j)?).map_err(|_| invalid())?;
    let (tail, outstanding) = headroom::pending(j)?;
    let payout = disburse::reserve(previous, &j.balances, outstanding)?;
    check_frame(c.limits, old as u64, frame, tail, payout)
}

fn check_frame(limits: court::Limits, old: u64, frame: u64, tail: u64, payout: u64) -> io::Result<()> {
    let max_frame = frame.checked_add(tail).and_then(|n| n.checked_add(4 + 73)).ok_or_else(invalid)?;
    let needed = max_frame.checked_mul(2).and_then(|n| n.checked_add(old.max(max_frame))).ok_or_else(invalid)?;
    if needed.checked_add(payout).ok_or_else(invalid)? > limits.body_and_undo_bytes {
        return Err(invalid());
    }
    Ok(())
}

// First controls the dedicated deposit only. A closed Publish can still
// carry paid material turns, a missed publication or a collection. Keep
// the existing pre-lock exclusion for an empty, nonterminal journal.
fn post_custody_history(row: &Selected, book: &Book, visit: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if row.locked.is_none() && book.entries.is_empty() {
        return Ok(());
    }
    liability::locked_cases(row, book)?;
    visit()
}

impl State {
    /// UTXO trial, before removing the dedicated output. Invalid prefixes
    /// leave the output in its original owner's script and do not consume
    /// a slot or authorize a substitute grant.
    pub fn gc2_court_trial_v3(&self, daa: u64, records: &[Carrier]) -> io::Result<bool> {
        let event = records.last().ok_or_else(invalid)?;
        let Some(checked) = self.court_selection_with_commitment(event.claim())? else { return Ok(false) };
        let (row, commitment) = (checked.row, checked.commitment);
        let now = Observed { block: event.at.block, daa, ms: event.at.ms };
        let parent = Observed::new(self.last_point().ok_or_else(invalid)?, self)?;
        if !now.follows(parent) || parent.block == now.block || row.locked.is_some() {
            return Ok(false);
        }
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let before = read_book(route, row.claim)?;
        if matches!(event.record, Record::First(..) | Record::Publish(..)) {
            origin::reopen_checked(&checked)?;
        }
        match plan(Pass::Trial(checked), &row, (parent, now), before, records, commitment) {
            Ok(next) => Ok(next.is_some()),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(false),
            Err(e) => Err(e),
        }
    }
    fn checked_docket_v3(&self, claim: Hash64) -> io::Result<Option<(Journal, Contract)>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(j) = read_book(route, claim)? else { return Ok(None) };
        let row = self.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
        let contract = history::check(route, &row, &j)?;
        Ok(Some((j, contract)))
    }

    /// Cold restore walks live material owners separately. After custody,
    /// the immutable docket can still own positive reserves, even if the
    /// slot now belongs to a later generation. A publication with no First
    /// still needs the original material charges and recovery history.
    pub fn visit_gc2_post_custody_holds_v3(
        &self,
        mut visit: impl FnMut(Selected, &Book, &[Carrier], &Contract) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(()) };
        for (claim, raw) in rows(route, DOCKET) {
            if self.qf1_material_required_at_tip(claim)? {
                continue;
            }
            let j = decode(raw)?;
            let row = self.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
            let contract = history::check(route, &row, &j)?;
            post_custody_history(&row, &j.book, || visit(row, &j.book, &j.accepted, &contract))?;
        }
        Ok(())
    }

    /// The standalone preflight has no transaction stream to authenticate
    /// a new Publish. Reopen the selected one before quoting a First.
    /// In-block Publish + First still go through Journal::append together.
    pub(super) fn check_published_price_v3(
        &self,
        book: &Book,
        s: &upload::Start,
        g14: Publication,
        economic: Option<Publication>,
    ) -> io::Result<()> {
        let (journal, contract) = self.checked_docket_v3(book.times.claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        if journal.g14 != g14 || journal.economic != economic || &journal.book != book {
            return Err(invalid());
        }
        let source = contract.sources.iter().find(|r| r.id == s.source).ok_or_else(invalid)?;
        journal.check_price(source, s)
    }

    /// The retained reader must also open the accepting blocks, contributing
    /// transactions and fee recipients. This callback borrows the same
    /// verified journal as the service account, including retired slots.
    pub fn visit_gc2_court_history_v3(
        &self,
        claim: Hash64,
        visit: impl FnOnce(&Book, &[Carrier]) -> io::Result<()>,
    ) -> io::Result<()> {
        self.visit_gc2_court_funding_v3(claim, |book, records, _| visit(book, records))
    }

    /// Reuse the registration opened by history::check. Do not reopen
    /// signer attestations per deposit or use a newer grant after reuse.
    pub fn visit_gc2_court_funding_v3(
        &self,
        claim: Hash64,
        visit: impl FnOnce(&Book, &[Carrier], &Contract) -> io::Result<()>,
    ) -> io::Result<()> {
        if let Some((j, contract)) = self.checked_docket_v3(claim)? {
            visit(&j.book, &j.accepted, &contract)?;
        }
        Ok(())
    }

    /// Reopen the signed reservations and all selected deposits, even
    /// after slot reuse. The returned inventory fences multi-page reads.
    /// Missing evidence or a changed branch invalidates the caller's
    /// scratch projection. This grants no right to spend a held share.
    pub fn visit_gc2_court_storage_v3(
        &self,
        claim: Hash64,
        resume_inventory: Option<Hash64>,
        visit: impl FnMut(court::accepted::StorageOriginals<'_>) -> io::Result<()>,
    ) -> io::Result<Option<Hash64>> {
        Ok(self.inspect_gc2_court_storage_v3(claim, resume_inventory, visit, |_| Ok(()))?.map(|(id, _)| id))
    }

    /// Project funding and provider rows from one authenticated journal.
    /// Neither signatures nor the body archive are reopened per provider.
    pub fn inspect_gc2_court_storage_v3<T>(
        &self,
        claim: Hash64,
        resume_inventory: Option<Hash64>,
        visit: impl FnMut(court::accepted::StorageOriginals<'_>) -> io::Result<()>,
        funding: impl FnOnce(&Book) -> io::Result<T>,
    ) -> io::Result<Option<(Hash64, T)>> {
        let Some((j, _)) = self.checked_docket_v3(claim)? else {
            return if resume_inventory.is_some() { Err(invalid()) } else { Ok(None) };
        };
        let id = court::accepted::StorageOriginals::visit(&j.book, &j.accepted, resume_inventory, visit)?;
        Ok(Some((id, funding(&j.book)?)))
    }

    pub fn gc2_court_publications_v3(&self, claim: Hash64) -> io::Result<Option<Publications>> {
        Ok(self.checked_docket_v3(claim)?.map(|(j, _)| j.book.times))
    }
    /// A retained liability or refund is not proof of subsequent UTXO
    /// payout. Preserve the signed recipient and the full generation.
    pub fn gc2_court_service_v3(&self, claim: Hash64) -> io::Result<Option<Book>> {
        Ok(self.checked_docket_v3(claim)?.map(|(j, _)| j.book))
    }

    /// Avoid decoding the journal twice for the client. Amounts require
    /// the operator's historical input scan and are never inferred here.
    pub fn gc2_court_service_basis_v3(
        &self,
        claim: Hash64,
    ) -> io::Result<Option<(Book, court::accepted::OrdinaryBasis)>> {
        let Some((j, _)) = self.checked_docket_v3(claim)? else { return Ok(None) };
        Ok(Some((j.book, court::accepted::OrdinaryBasis::derive(&j.accepted)?)))
    }
}

pub(super) fn update(
    builder: &mut TransitionBuilder<'_>,
    row: &Selected,
    parent: Observed,
    now: Observed,
    commitment: Hash64,
    prepared: &mut PaidCases,
) -> Result<(), Error> {
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch(invalid()))?;
    let records = &builder.extras.gc2_court_records;
    if !route.aux.contains_key(&(TABLE, key(DOCKET, row.claim))) && !records.iter().any(|e| e.claim() == row.claim) {
        return Ok(());
    }
    let old = read_book(route, row.claim).map_err(origin::failure)?;
    let next = if records.iter().any(|event| event.claim() == row.claim) {
        Some(prepared.take(route, row, parent, now, commitment, old, records).map_err(origin::failure)?)
    } else {
        plan(Pass::Selected(&builder.state, route), row, (parent, now), old, records, commitment).map_err(origin::failure)?
    };
    if let Some((journal, previous)) = next {
        ruling::check_disclosure(route, row, &journal).map_err(origin::failure)?;
        let bytes = borsh::to_vec(&journal).map_err(origin::failure)?;
        disburse::enqueue(builder, &previous, &journal.balances)?;
        builder.write_kernel_row_encoded_v1(TABLE, &key(DOCKET, row.claim), Some(&bytes))?;
    }
    Ok(())
}

pub(super) fn checked_through(route: &Route, row: &Selected, now: Observed) -> io::Result<()> {
    if let Some(j) = read_book(route, row.claim)?
        && (!j.covers(now.ms)
            || j.book.times.certified != row.certificate_position())
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod post_custody_tests {
    use super::*;

    #[test]
    fn released_publish_without_first_reopens_the_material_cut_and_retries_missing_history() {
        let h = Hash64::from_u64_word;
        let (mut book, _) = upload::test_filing_at(Some(Position { block: h(33), ms: 2001, group: 0, order: 1 }));
        let observed = |block, ms| Observed { block, daa: 7, ms };
        let lock = observed(h(44), book.times.limits.lock_ms);
        let (certificate, at) = book.times.certified.unwrap();
        let row = Selected {
            reservation: book.scope.reservation,
            claim: book.times.claim,
            original: observed(book.times.original, book.times.limits.exec_ms),
            work: h(41),
            g14: Some((observed(h(42), book.times.limits.latest_g14_ms), h(43))),
            certificate: Some((observed(at.block, at.ms), certificate)),
            adverse: None,
            missed: Some((observed(h(33), 2001), Failure::CertifiedUnsettled)),
            locked: Some(lock),
        };
        // An unfinished funded First must still have its live owner.
        assert!(post_custody_history(&row, &book, || panic!("unreleased deposit")).is_err());
        book.entries.clear();
        book.slots.clear();
        book.spent.clear();
        book.check_snapshot().unwrap();
        let before = Selected { locked: None, ..row };
        post_custody_history(&before, &book, || panic!("no terminal cut")).unwrap();
        let missing = post_custody_history(&row, &book, || Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        let mut restored = None;
        post_custody_history(&row, &book, || {
            assert!(money::derive(&book)?.is_empty());
            let mut account = court::MaterialAccount::default();
            account.duties.insert(
                h(48),
                court::MaterialDuty {
                    offence: h(49),
                    bond: crate::palw_state_v2::PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(50), 0)),
                    lot: 1,
                    requested: observed(h(33), 2001),
                    deadline_exclusive_daa: 8,
                    reply: Some(observed(h(34), 2001)),
                    inconclusive: None,
                },
            );
            for (id, response, block, amount) in [(51, false, 33, 7), (52, true, 34, 3)] {
                account.charges.insert(
                    h(id),
                    court::MaterialCharge {
                        block: h(block),
                        daa: 7,
                        ms: 2001,
                        response,
                        reference: false,
                        input: crate::tx::TransactionOutpoint::new(h(id + 10), 0),
                        payer: h(47),
                        amount,
                    },
                );
            }
            restored = liability::reconstruct(&row, book.times.limits, Some(lock), &account)?;
            Ok(())
        })
        .unwrap();
        let fixed = restored.unwrap();
        assert_eq!((fixed.native_fees_at_cut, fixed.native_fees_after_cut, fixed.pending_at_cut), (7, 3, 1));
        assert!(post_custody_history(&Selected { missed: None, ..row }, &book, || panic!("lost miss")).is_err());
    }
}
