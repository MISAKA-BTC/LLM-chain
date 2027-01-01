//! A finite, canonically ordered set of authenticated public packets under
//! one grant and round. All four original owners sign the exact same list.
//! No secret packets, local storage estimates or replacement deadlines enter
//! either the receipt or the selected transfer.
//!
//! This is the payload of an authorized, funded native transition. It does
//! not allocate a transaction tag, authorize a fee or activate a market.
use super::*;
use crate::palw_fast_final600::ConsensusTimeMs;
use crate::palw_state_v2::fast_cycle;

pub const CONTEXT: &[u8] = b"MISAKA/TB1/market-custody-batch/v1";
const ROWS: &[u8] = b"MISAKA/TB1/market-custody-reference-list/v1";
// Eight worst-case originals, references, indexes and reservation metadata
// fit in a single existing 64 KiB synchronous market-store write.
pub const MAX_BATCH: usize = 8;
type Slot = [u8; 4];

/// A compact selected key. Public packet phase is 0..=2, Ready is 3.
/// Zero padding has one representation and cannot be interpreted as a row.
fn source(round: Hash64, slot: Slot) -> io::Result<Vec<u8>> {
    let [phase, dealer, sender, dest] = slot;
    if dealer >= 4 || sender >= 4 {
        return Err(invalid());
    }
    match phase {
        0 if dest < 4 && sender != dest => {}
        1 if dest < 4 && sender == dealer => {}
        2 if dest == 4 => {}
        3 if dest == 0 => return Ok([READY, round.as_byte_slice(), &[dealer, sender]].concat()),
        _ => return Err(invalid()),
    }
    Ok([PUBLIC, round.as_byte_slice(), &slot].concat())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CustodyBatch {
    pub lease: Hash64,
    pub model: Hash64,
    pub opening: Hash64,
    pub lane: u16,
    pub grant: Hash64,
    pub round: Hash64,
    count: u8,
    slots: [Slot; MAX_BATCH],
    references: Hash64,
}
wire_struct!(CustodyBatch;Hash64,Hash64,Hash64,u16,Hash64,Hash64,u8,[Slot;MAX_BATCH],Hash64);

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct SignedBatch {
    pub terms: CustodyBatch,
    pub signatures: Signatures,
}
wire_struct!(SignedBatch;CustodyBatch,Signatures);

pub struct Original<'a> {
    pub source: Vec<u8>,
    pub raw: &'a [u8],
    pub reference: Reference,
}

impl CustodyBatch {
    pub fn id(&self) -> Hash64 {
        hash(CONTEXT, self)
    }
    pub fn count(&self) -> usize {
        usize::from(self.count)
    }

    pub fn sources(&self) -> io::Result<Vec<Vec<u8>>> {
        let n = self.count();
        if !(1..=MAX_BATCH).contains(&n)
            || self.slots[n..].iter().any(|s| *s != [0; 4])
            || self.slots[..n].windows(2).any(|s| s[0] >= s[1])
            || self.round == Hash64::default()
            || self.references == Hash64::default()
        {
            return Err(invalid());
        }
        self.slots[..n].iter().map(|slot| source(self.round, *slot)).collect()
    }

    /// Recreate a batch from references reread from the durable store.
    /// No caller-supplied identity or accounting claim replaces a row.
    pub fn check_references(&self, c: &Capacity, rows: &[Reference]) -> io::Result<()> {
        if c.lease != Some(self.lease)
            || c.model != self.model
            || c.opening != self.opening
            || c.id() != self.grant
            || c.lane != self.lane
            || rows.len() != self.count()
            || rows.len() > MAX_BATCH
        {
            return Err(invalid());
        }
        let keys = self.sources()?;
        let first = rows.first().ok_or_else(invalid)?;
        for (key, r) in keys.iter().zip(rows) {
            if r.grant != self.grant
                || r.lease != self.lease
                || r.model != self.model
                || r.opening != self.opening
                || r.lane != self.lane
                || r.round != self.round
                || r.boundary != first.boundary
                || r.sequence != first.sequence
                || r.source != packet_id(key)
                || r.length == 0
                || r.length as usize > MAX_ORIGINAL_BYTES
                || r.original == Hash64::default()
                || r.accepted.daa_score >= c.until_daa
                || r.accepted.clock_ms >= c.until_ms
            {
                return Err(invalid());
            }
        }
        if hash(ROWS, &rows) != self.references {
            return Err(invalid());
        }
        Ok(())
    }

    /// The only material eligible for a new handoff is taken from the
    /// current selected ledger. After GC use the existing restore reader.
    pub fn originals<'a>(&self, state: &'a PalwChainStateV2, c: &Capacity) -> io::Result<Vec<Original<'a>>> {
        let mut out = Vec::with_capacity(MAX_BATCH);
        for key in self.sources()? {
            let raw = read(state, &key).ok_or_else(invalid)?;
            let reference = Reference::selected(state, c, &key, raw)?;
            out.push(Original { source: key, raw, reference });
        }
        let refs: Vec<_> = out.iter().map(|item| item.reference).collect();
        self.check_references(c, &refs)?;
        Ok(out)
    }
}

fn compose(c: &Capacity, round: Hash64, slots: [Slot; MAX_BATCH], rows: &[Reference]) -> io::Result<CustodyBatch> {
    if !(1..=MAX_BATCH).contains(&rows.len()) {
        return Err(invalid());
    }
    let terms = CustodyBatch {
        lease: c.lease.ok_or_else(invalid)?,
        model: c.model,
        opening: c.opening,
        lane: c.lane,
        grant: c.id(),
        round,
        count: rows.len() as u8,
        slots,
        references: hash(ROWS, &rows),
    };
    terms.check_references(c, rows)?;
    Ok(terms)
}

/// Worker selection is deterministic at a given parent. Late arrivals
/// cannot alter an already signed set. Exact key slots are carried so that
/// ordering and membership never depend on local packet arrival time.
pub fn next_batch(state: &PalwChainStateV2, c: &Capacity, round: Hash64) -> io::Result<Option<CustodyBatch>> {
    let lease = c.lease.ok_or_else(invalid)?;
    payment::selected(state, c)?;
    let (cycle, _) = state.fast_vss_round(round)?.ok_or_else(invalid)?;
    if cycle.plan.lease != lease
        || cycle.plan.listing_pair().is_none_or(|p| p / fast_vss::listing::PAIRS != c.lane)
        || cycle.reclaimed_at.is_some()
        || capacity(state, Some(lease), c.model, c.opening, c.lane)? != *c
    {
        return Err(invalid());
    }
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let mut slots = [[0; 4]; MAX_BATCH];
    let mut rows = Vec::with_capacity(MAX_BATCH);
    for (base, limit) in [(PUBLIC, crypto::MAX_PUBLIC_RECORDS), (READY, crypto::MAX_READY_RECORDS)] {
        let prefix = [base, round.as_byte_slice()].concat();
        for (n, ((table, k), raw)) in route.aux.range((TABLE, prefix.clone())..).enumerate() {
            if *table != TABLE || !k.starts_with(&prefix) {
                break;
            }
            if n >= limit {
                return Err(invalid());
            }
            let suffix = &k[prefix.len()..];
            let slot = if base == PUBLIC {
                <Slot>::try_from(suffix).map_err(|_| invalid())?
            } else {
                let [dealer, holder] = <[u8; 2]>::try_from(suffix).map_err(|_| invalid())?;
                [3, dealer, holder, 0]
            };
            if *k != source(round, slot)? {
                return Err(invalid());
            }
            if selected_transfer(state, lease, k, raw)? {
                continue;
            }
            let r = Reference::selected(state, c, k, raw)?;
            slots[rows.len()] = slot;
            rows.push(r);
            if rows.len() == MAX_BATCH {
                return compose(c, round, slots, &rows).map(Some);
            }
        }
    }
    if rows.is_empty() { Ok(None) } else { compose(c, round, slots, &rows).map(Some) }
}

type OwnedOriginal = (Vec<u8>, Vec<u8>, Reference);

/// A prior receipt is idempotent only for the complete, same signed set.
/// Reject partial overlap before writing even the first usage index.
fn already_selected(previous: &[Option<Hash64>], receipt: Hash64) -> io::Result<bool> {
    if previous.is_empty() || previous.len() > MAX_BATCH || receipt == Hash64::default() {
        return Err(invalid());
    }
    if previous.iter().all(Option::is_none) {
        return Ok(false);
    }
    if previous.iter().all(|r| *r == Some(receipt)) {
        return Ok(true);
    }
    Err(invalid())
}

impl SignedBatch {
    pub fn verify_selected(&self, state: &PalwChainStateV2, c: &Capacity) -> io::Result<bool> {
        self.inspect(state, c).map(|(_, replay)| replay)
    }

    fn inspect<'a>(&self, state: &'a PalwChainStateV2, c: &Capacity) -> io::Result<(Vec<Original<'a>>, bool)> {
        let items = self.terms.originals(state, c)?;
        verify(&c.keys(state)?, &self.signatures, self.terms.id(), CONTEXT)?;
        let previous = items
            .iter()
            .map(|item| selected_record(state, self.terms.lease, &item.source).map(|record| record.map(|r| r.receipt)))
            .collect::<io::Result<Vec<_>>>()?;
        let replay = already_selected(&previous, hash(CONTEXT, self))?;
        Ok((items, replay))
    }
}

/// Only a native caller owning the authenticated payer, mass/work
/// reservation and transaction rollback may commit these writes. The
/// original contract and selected grant are checked again at acceptance.
pub(super) fn install_batch(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    clock: ConsensusTimeMs,
    signed: &SignedBatch,
) -> Result<(), PalwStateV2Error> {
    let t = signed.terms;
    let c = capacity(&b.state, Some(t.lease), t.model, t.opening, t.lane).map_err(|_| BAD)?;
    if b.extras.tb1_edge_rules.is_none_or(|v| v.version != EDGE_MARKET_VERSION || v.id() != c.rules)
        || selected_guard(&b.state, t.lease).map_err(|_| BAD)? != Some(c.rules)
    {
        return Err(BAD);
    }
    let (items, replay) = signed.inspect(&b.state, &c).map_err(|_| BAD)?;
    if replay {
        return Ok(());
    }
    if point.daa_score >= c.until_daa
        || clock.0 >= c.until_ms
        || items.iter().any(|item| {
            let a = item.reference.accepted;
            a.block == point.block || a.blue_score > point.blue_score || a.daa_score > point.daa_score || a.clock_ms > clock.0
        })
    {
        return Err(BAD);
    }
    let rows = items.into_iter().map(|item| (item.source, item.raw.to_vec(), item.reference)).collect();
    write_verified(b, &c, hash(CONTEXT, signed), rows)
}

/// Used by both the single and batch receipt after signature, exact source
/// and overlap checks. Preserve the same per-reference ledger and undo
/// order. No payload credit before all input and grant checks succeed.
pub(super) fn write_verified(
    b: &mut TransitionBuilder<'_>,
    c: &Capacity,
    receipt: Hash64,
    rows: Vec<OwnedOriginal>,
) -> Result<(), PalwStateV2Error> {
    let lease = c.lease.ok_or(BAD)?;
    payment::selected(&b.state, c).map_err(|_| BAD)?;
    let usage_key = index(b'U', Some(lease), c.id());
    let mut used = read(&b.state, &usage_key).map(borsh::from_slice::<Usage>).transpose().map_err(|_| BAD)?.unwrap_or_default();
    let mut writes = Vec::with_capacity(rows.len());
    let mut payload = 0u64;
    for (key, raw, r) in rows {
        let transfer_key = index(b'T', Some(lease), r.source);
        let transfer = Transfer { reference: r, receipt };
        let extent = u64::from(r.length) + (transfer_key.len() + borsh::to_vec(&transfer).map_err(|_| BAD)?.len()) as u64;
        used.add(c, extent)?;
        let packet: fast_vss::AcceptedCyclePacketV1 = borsh::from_slice(&raw).map_err(|_| BAD)?;
        payload = payload.checked_add(packet.payload.len() as u64).ok_or(BAD)?;
        writes.push((transfer_key, transfer, used, key, raw));
    }
    if payload == 0 || payload > fast_cycle::retained_stock(&b.state, lease).map_err(|_| BAD)? {
        return Err(BAD);
    }
    for (transfer_key, transfer, usage, key, raw) in writes {
        b.write_kernel_row_encoded_v1(TABLE, &usage_key, Some(&usage))?;
        b.write_kernel_row_encoded_v1(TABLE, &transfer_key, Some(&transfer))?;
        fast_vss::listing::apply_transfer(b, lease, &key, &raw)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
