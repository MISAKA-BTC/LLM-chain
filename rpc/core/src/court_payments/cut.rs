//! One selected walk, two observations. The earlier list is the exact
//! subsequence of the current display which existed when publication
//! first failed. Later filings may occupy any position in today's order.
use super::*;
use kaspa_consensus_core::api::CourtServiceCutV3;

pub const CUT_VIEW: &str = "gc2-court-service-cut-v3";
const CUT_BYTES: usize = SOURCE_BYTES * 2;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Both {
    current: Envelope,
    block: Hash64,
    sources: String,
    paid: String,
    queued: String,
    visible: Vec<Line>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CutObservation {
    pub current: LedgerObservation,
    pub earlier: CourtServiceCutV3,
}

impl CutObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        ledger: CourtServiceLedgerV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let cut = ledger.at_miss.ok_or_else(bad)?;
        if ledger.visible.len() > DISPLAYED_FILINGS || cut.visible.len() > ledger.visible.len() {
            return Err(bad());
        }
        let line = |r: CourtSourcePaymentV3| Line { source: r.source, paid: r.paid.to_string(), queued: r.queued.to_string() };
        let w = Both {
            current: Envelope {
                totals: Wire::new(CUT_VIEW, genesis, query, generation, epoch, ledger.totals),
                visible: ledger.visible.into_iter().map(line).collect(),
            },
            block: cut.block,
            sources: cut.sources.to_string(),
            paid: cut.paid.to_string(),
            queued: cut.queued.to_string(),
            visible: cut.visible.into_iter().map(line).collect(),
        };
        let view_json = serde_json::to_string(&w).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: ledger.totals.parent_daa, view_json };
        Self::decode(&reply, genesis, query, ledger.totals.committed_root)?;
        Ok(reply)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available || !reply.found || reply.view_json.len() > CUT_BYTES || [genesis, root].contains(&Hash64::default()) {
            return Err(bad());
        }
        let w: Both = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        let current = LedgerObservation::checked(w.current, CUT_VIEW, reply.now_daa, genesis, query, root)?;
        let earlier =
            Snapshot { block: w.block, sources: w.sources, paid: w.paid, queued: w.queued, visible: w.visible }.against(&current)?;
        Ok(Self { current, earlier })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    block: Hash64,
    sources: String,
    paid: String,
    queued: String,
    visible: Vec<Line>,
}

impl Snapshot {
    fn against(self, current: &LedgerObservation) -> io::Result<CourtServiceCutV3> {
        let w = self;
        let sources: u64 = decimal(&w.sources)?;
        let paid: u128 = decimal(&w.paid)?;
        let queued: u128 = decimal(&w.queued)?;
        let hidden = sources.checked_sub(w.visible.len() as u64).ok_or_else(bad)?;
        let unseen = current.totals.sources - current.visible.len() as u64;
        if w.block == Hash64::default()
            || sources > current.totals.sources
            || hidden > unseen
            || w.visible.len() > current.visible.len()
        {
            return Err(bad());
        }
        let mut now_paid = current.totals.paid;
        let mut now_queued = current.totals.queued;
        for n in &current.visible {
            now_paid = now_paid.checked_sub(n.paid.into()).ok_or_else(bad)?;
            now_queued = now_queued.checked_sub(n.queued.into()).ok_or_else(bad)?;
        }
        let mut p = paid;
        let mut q = queued;
        let mut visible = Vec::with_capacity(w.visible.len());
        let mut now = current.visible.iter();
        for r in w.visible {
            let n = now.find(|n| n.source == r.source).ok_or_else(bad)?;
            let line = CourtSourcePaymentV3 { source: r.source, paid: decimal(&r.paid)?, queued: decimal(&r.queued)? };
            let due = line.paid.checked_add(line.queued).ok_or_else(bad)?;
            if due == 0 || line.paid > n.paid || due > n.paid.checked_add(n.queued).ok_or_else(bad)? {
                return Err(bad());
            }
            p = p.checked_sub(u128::from(line.paid)).ok_or_else(bad)?;
            q = q.checked_sub(u128::from(line.queued)).ok_or_else(bad)?;
            visible.push(line);
        }
        let due = p.checked_add(q).ok_or_else(bad)?;
        // Each later hidden deposit must still have room for its
        // own first delivery after preserving the earlier liabilities.
        let minimum = due.checked_add(u128::from(unseen - hidden)).ok_or_else(bad)?;
        if p > now_paid
            || minimum > now_paid.checked_add(now_queued).ok_or_else(bad)?
            || !possible_credits(hidden, due)
        {
            return Err(bad());
        }
        Ok(CourtServiceCutV3 { block: w.block, sources, paid, queued, visible })
    }
}

mod credits;
pub use credits::{BATCH_VIEW, BatchObservation, BOOKED_VIEW, BookedObservation, REPORTER_VIEW, ReporterObservation, INVENTORY_VIEW, InventoryObservation, CREDITS_VIEW, CreditObservation};
mod lock;
pub use lock::{LOCK_VIEW, LockObservation};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_later_delivery_cannot_be_counted_in_an_earlier_cut() {
        let h = Hash64::from_u64_word;
        let current = LedgerObservation {
            totals: Observation { sources: 34, paid: 3, queued: 35, parent_daa: 2, generation: 1, import_epoch: 1 },
            visible: (1..=32).map(|i| CourtSourcePaymentV3 { source: h(i), paid: 0, queued: 1 }).collect(),
        };
        let earlier = |q: u64| Snapshot {
            block: h(91), sources: "1".into(), paid: "2".into(), queued: q.to_string(), visible: vec![],
        }.against(&current);
        assert!(earlier(3).is_ok());
        assert!(earlier(4).is_err());
    }

    #[test]
    fn cut_view_reopens_the_same_source_subsequence_and_never_backdates_a_drain() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let totals = CourtServicePaymentsV3 { committed_root: h(4), parent_daa: 11, sources: 3, paid: 18, queued: 2 };
        let line = |id, paid, queued| CourtSourcePaymentV3 { source: h(id), paid, queued };
        let cut = CourtServiceCutV3 { block: h(9), sources: 2, paid: 4, queued: 8, visible: vec![line(7, 3, 7), line(8, 1, 1)] };
        let encode = |c| {
            CutObservation::encode(
                h(5),
                q,
                8,
                6,
                CourtServiceLedgerV3 {
                    booked_services: None,
                    failure_batch: None,
                    reporter: None,
                    inventory: None,
                    credits: None,
                    totals,
                    visible: vec![line(6, 5, 0), line(7, 10, 0), line(8, 3, 2)],
                    at_miss: c,
                    at_lock: None,
                },
            )
        };
        let reply = encode(Some(cut.clone())).unwrap();
        assert_eq!(CutObservation::decode(&reply, h(5), q, h(4)).unwrap().earlier, cut);
        assert!(LedgerObservation::decode(&reply, h(5), q, h(4)).is_err());
        assert!(CutObservation::decode(&reply, h(5), q, h(6)).is_err());
        assert!(encode(None).is_err());
        let mut reversed = cut.clone();
        reversed.visible.reverse();
        assert!(encode(Some(reversed)).is_err());
        let mut bad = cut.clone();
        bad.visible[1] = line(8, 4, 0);
        bad.paid = 7;
        bad.queued = 7;
        assert!(encode(Some(bad)).is_err());
        let mut missing = cut;
        missing.visible.pop();
        assert!(encode(Some(missing)).is_err());
        assert!(encode(Some(CourtServiceCutV3 { block: h(9), sources: 0, paid: 0, queued: 0, visible: vec![] })).is_ok());
    }
}
