//! Read-only GC2 claim accounting at a pinned state-carriage cut. Only
//! actual selected coinbase drains contribute to the paid amount.
use crate::GetPalwFenceScheduleResponse;
use kaspa_consensus_core::{
    Hash64,
    api::{CourtServiceLedgerV3, CourtServicePaymentsV3, CourtSourcePaymentV3},
    palw_gc2::court_v3::upload::DISPLAYED_FILINGS,
};
use serde::{Deserialize, Serialize};
use std::io;

mod native;
pub use native::{NATIVE_VIEW, NativeObservation};
mod material;
pub use material::{MATERIAL_VIEW, MaterialObservation};
mod cut;
pub use cut::{BATCH_VIEW, BatchObservation, BOOKED_VIEW, BookedObservation, REPORTER_VIEW, ReporterObservation, INVENTORY_VIEW, InventoryObservation, CREDITS_VIEW, CreditObservation, CUT_VIEW, CutObservation, LOCK_VIEW, LockObservation};

pub const VIEW: &str = "gc2-court-service-payments-v3";
pub const MAX_BYTES: usize = 2048;
// Preserve the strict aggregate-only reader and its existing response bound.
pub const SOURCE_VIEW: &str = "gc2-court-service-sources-v3";
const SOURCE_BYTES: usize = MAX_BYTES + DISPLAYED_FILINGS * 256;

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent Court service payment observation")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub tip: Hash64,
    pub parent: Hash64,
    pub claim: Hash64,
}

impl Query {
    pub fn key(self) -> io::Result<String> {
        if self.tip == self.parent || [self.tip, self.parent, self.claim].contains(&Hash64::default()) {
            return Err(bad());
        }
        Ok(format!("{}/{}/{}", self.tip, self.parent, self.claim))
    }
    pub fn parse(key: &str) -> io::Result<Self> {
        if key.len() != 386 {
            return Err(bad());
        }
        let mut parts = key.split('/');
        let mut hash = || parts.next().filter(|s| s.len() == 128).and_then(|s| s.parse::<Hash64>().ok()).ok_or_else(bad);
        let query = Self { tip: hash()?, parent: hash()?, claim: hash()? };
        if query.key()? != key {
            return Err(bad());
        }
        Ok(query)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wire {
    kind: String,
    genesis: Hash64,
    query: Query,
    committed_root: Hash64,
    parent_daa: String,
    generation: String,
    import_epoch: String,
    sources: String,
    paid: String,
    queued: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Observation {
    pub generation: u64,
    pub import_epoch: u64,
    pub parent_daa: u64,
    pub sources: u64,
    pub paid: u128,
    pub queued: u128,
}

fn decimal<T: std::str::FromStr + ToString>(s: &str) -> io::Result<T> {
    s.parse::<T>().ok().filter(|n| n.to_string() == s).ok_or_else(bad)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    source: Hash64,
    paid: String,
    queued: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    totals: Wire,
    visible: Vec<Line>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LedgerObservation {
    pub totals: Observation,
    pub visible: Vec<CourtSourcePaymentV3>,
}

impl Wire {
    fn new(kind: &str, genesis: Hash64, query: Query, generation: u64, import_epoch: u64, cut: CourtServicePaymentsV3) -> Self {
        Self {
            kind: kind.into(),
            genesis,
            query,
            committed_root: cut.committed_root,
            parent_daa: cut.parent_daa.to_string(),
            generation: generation.to_string(),
            import_epoch: import_epoch.to_string(),
            sources: cut.sources.to_string(),
            paid: cut.paid.to_string(),
            queued: cut.queued.to_string(),
        }
    }
}

impl Observation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        import_epoch: u64,
        cut: CourtServicePaymentsV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let wire = Wire::new(VIEW, genesis, query, generation, import_epoch, cut);
        let view_json = serde_json::to_string(&wire).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: cut.parent_daa, view_json };
        Self::decode(&reply, genesis, query, cut.committed_root)?;
        Ok(reply)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, committed_root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available
            || !reply.found
            || reply.view_json.len() > MAX_BYTES
            || [genesis, committed_root].contains(&Hash64::default())
        {
            return Err(bad());
        }
        let w: Wire = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        Self::checked(w, VIEW, reply.now_daa, genesis, query, committed_root)
    }

    fn checked(w: Wire, kind: &str, daa: u64, genesis: Hash64, query: Query, committed_root: Hash64) -> io::Result<Self> {
        if w.kind != kind || w.query != query || w.genesis != genesis || w.committed_root != committed_root {
            return Err(bad());
        }
        let observed = Self {
            generation: decimal(&w.generation)?,
            import_epoch: decimal(&w.import_epoch)?,
            parent_daa: decimal(&w.parent_daa)?,
            sources: decimal(&w.sources)?,
            paid: decimal(&w.paid)?,
            queued: decimal(&w.queued)?,
        };
        if observed.parent_daa != daa
            || observed.sources == 0
            || observed.paid.checked_add(observed.queued).is_none_or(|due| due > u128::from(observed.sources) * u128::from(u64::MAX))
        {
            return Err(bad());
        }
        Ok(observed)
    }
}

// Each deposited source has at least one positive delivery. Its
// occupation burn can never appear in the credited or paid columns.
fn possible_credits(sources: u64, credits: u128) -> bool {
    let n = u128::from(sources);
    (n..=n * u128::from(u64::MAX - 1)).contains(&credits)
}

impl LedgerObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        import_epoch: u64,
        ledger: CourtServiceLedgerV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        if ledger.visible.len() > DISPLAYED_FILINGS {
            return Err(bad());
        }
        let envelope = Envelope {
            totals: Wire::new(SOURCE_VIEW, genesis, query, generation, import_epoch, ledger.totals),
            visible: ledger
                .visible
                .into_iter()
                .map(|r| Line { source: r.source, paid: r.paid.to_string(), queued: r.queued.to_string() })
                .collect(),
        };
        let view_json = serde_json::to_string(&envelope).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: ledger.totals.parent_daa, view_json };
        Self::decode(&reply, genesis, query, ledger.totals.committed_root)?;
        Ok(reply)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, committed_root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available
            || !reply.found
            || reply.view_json.len() > SOURCE_BYTES
            || [genesis, committed_root].contains(&Hash64::default())
        {
            return Err(bad());
        }
        let envelope: Envelope = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        Self::checked(envelope, SOURCE_VIEW, reply.now_daa, genesis, query, committed_root)
    }

    fn checked(envelope: Envelope, kind: &str, daa: u64, genesis: Hash64, query: Query, committed_root: Hash64) -> io::Result<Self> {
        let totals = Observation::checked(envelope.totals, kind, daa, genesis, query, committed_root)?;
        let shown = totals.sources.min(DISPLAYED_FILINGS as u64);
        if envelope.visible.len() as u64 != shown {
            return Err(bad());
        }
        let mut seen = std::collections::BTreeSet::new();
        let (mut paid, mut queued) = (totals.paid, totals.queued);
        let mut visible = Vec::with_capacity(envelope.visible.len());
        for row in envelope.visible {
            let source = row.source;
            let line = CourtSourcePaymentV3 { source, paid: decimal(&row.paid)?, queued: decimal(&row.queued)? };
            if source == Hash64::default() || !seen.insert(source) || !possible_credits(1, u128::from(line.paid) + u128::from(line.queued)) {
                return Err(bad());
            }
            paid = paid.checked_sub(u128::from(line.paid)).ok_or_else(bad)?;
            queued = queued.checked_sub(u128::from(line.queued)).ok_or_else(bad)?;
            visible.push(line);
        }
        // A complete display must exhaust each column, not only their sum.
        let hidden = totals.sources - shown;
        if !possible_credits(hidden, paid.checked_add(queued).ok_or_else(bad)?) {
            return Err(bad());
        }
        Ok(Self { totals, visible })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payment_view_rejects_other_parents_short_histories_and_noncanonical_totals() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let key = q.key().unwrap();
        assert_eq!(Query::parse(&key).unwrap(), q);
        assert!(Query::parse(&format!("{key}/")).is_err());
        assert!(Query { tip: q.parent, ..q }.key().is_err());
        let cut = CourtServicePaymentsV3 { committed_root: h(4), parent_daa: 99, sources: 2, paid: 1u128 << 64, queued: 21 };
        let mut reply = Observation::encode(h(5), q, 7, 11, cut).unwrap();
        let read = |r: &GetPalwFenceScheduleResponse| Observation::decode(r, h(5), q, h(4));
        let result = read(&reply).unwrap();
        assert_eq!((result.paid, result.queued, result.generation, result.import_epoch), (1u128 << 64, 21, 7, 11));
        assert!(Observation::decode(&reply, h(5), Query { parent: h(6), ..q }, h(4)).is_err());
        assert!(Observation::decode(&reply, h(5), q, h(6)).is_err());
        assert!(Observation::encode(h(5), q, 7, 11, CourtServicePaymentsV3 { sources: 1, ..cut }).is_err());
        reply.found = false;
        assert!(read(&reply).is_err());
        reply.found = true;
        reply.now_daa += 1;
        assert!(read(&reply).is_err());
        reply.now_daa -= 1;
        reply.view_json = reply.view_json.replace("\"21\"", "\"021\"");
        assert!(read(&reply).is_err());
    }

    #[test]
    fn source_view_preserves_both_columns_and_the_legacy_reader_rejects_it() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let encode = |ledger| LedgerObservation::encode(h(5), q, 7, 11, ledger);
        let visible: Vec<_> = (1..=32).map(|i| CourtSourcePaymentV3 { source: h(i), paid: u64::MAX - 1 - i, queued: i }).collect();
        let paid = visible.iter().map(|r| u128::from(r.paid)).sum();
        let queued = visible.iter().map(|r| u128::from(r.queued)).sum();
        let totals = CourtServicePaymentsV3 { committed_root: h(4), parent_daa: 9, sources: 32, paid, queued };
        let ledger = CourtServiceLedgerV3 { booked_services: None, failure_batch: None, reporter: None, inventory: None, credits: None, totals, visible, at_miss: None, at_lock: None };
        let reply = encode(ledger.clone()).unwrap();
        assert_eq!(LedgerObservation::decode(&reply, h(5), q, h(4)).unwrap().visible, ledger.visible);
        assert!(Observation::decode(&reply, h(5), q, h(4)).is_err());
        let legacy = Observation::encode(h(5), q, 7, 11, totals).unwrap();
        assert!(LedgerObservation::decode(&legacy, h(5), q, h(4)).is_err());
        let mut bad = ledger.clone();
        bad.visible.pop();
        assert!(encode(bad).is_err());
        let mut bad = ledger.clone();
        bad.visible[0].source = h(2);
        assert!(encode(bad).is_err());
        let mut bad = ledger.clone();
        bad.visible[0].paid -= 1;
        bad.visible[0].queued += 1;
        assert!(encode(bad).is_err());
        let mut hidden = ledger;
        hidden.totals.sources += 1;
        assert!(encode(hidden.clone()).is_err());
        hidden.totals.queued += u128::from(u64::MAX - 1);
        assert!(encode(hidden.clone()).is_ok());
        hidden.totals.paid += 1;
        assert!(encode(hidden).is_err());
    }
}
