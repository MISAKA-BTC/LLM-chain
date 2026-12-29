//! One bounded response for deposits, cuts, and original positive credits.
//! Credit amounts are individual contributions. A drained output is shared.
use super::*;
use kaspa_consensus_core::{
    api::{CourtCreditsV3, CourtDrainV3, CourtLegV3},
    palw_gc2::court_v3::upload::{ServiceCredit, ServicePurpose},
};
use std::collections::BTreeMap;

mod inventory;
pub use inventory::{BATCH_VIEW, BatchObservation, BOOKED_VIEW, BookedObservation, REPORTER_VIEW, ReporterObservation, INVENTORY_VIEW, InventoryObservation};

pub const CREDITS_VIEW: &str = "gc2-court-service-credits-v3";
const BYTES: usize = 3 * SOURCE_BYTES + MAX_BYTES + 1024 * DISPLAYED_FILINGS;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    current: Envelope,
    missed: Vec<Snapshot>,
    locked: Vec<Snapshot>,
    count: String,
    paid: [String; 3],
    queued: [String; 3],
    rows: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
enum Purpose {
    Delivery(u32),
    Judgment,
    Refund,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    source: Hash64,
    block: Hash64,
    recipient: Hash64,
    purpose: Purpose,
    amount: String,
    drain: Vec<Output>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    block: Hash64,
    transaction: Hash64,
    index: Vec<u32>,
    value: String,
}

pub struct CreditObservation {
    pub current: LedgerObservation,
    pub missed: Option<CourtServiceCutV3>,
    pub locked: Option<CourtServiceCutV3>,
    pub credits: CourtCreditsV3,
}

fn single<T>(mut items: Vec<T>) -> io::Result<Option<T>> {
    if items.len() > 1 {
        return Err(bad());
    }
    Ok(items.pop())
}

impl CreditObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        ledger: CourtServiceLedgerV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let totals = ledger.totals;
        let report = Self::report(CREDITS_VIEW, genesis, query, generation, epoch, ledger)?;
        let view_json = serde_json::to_string(&report).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: totals.parent_daa, view_json };
        Self::decode(&reply, genesis, query, totals.committed_root)?;
        Ok(reply)
    }

    fn report(
        kind: &str,
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        ledger: CourtServiceLedgerV3,
    ) -> io::Result<Report> {
        let credits = ledger.credits.ok_or_else(bad)?;
        if credits.visible.len() > DISPLAYED_FILINGS || ledger.visible.len() > DISPLAYED_FILINGS {
            return Err(bad());
        }
        let line = |r: CourtSourcePaymentV3| Line { source: r.source, paid: r.paid.to_string(), queued: r.queued.to_string() };
        let snapshot = |c: CourtServiceCutV3| -> io::Result<Snapshot> {
            if c.visible.len() > DISPLAYED_FILINGS {
                return Err(bad());
            }
            Ok(Snapshot {
                block: c.block,
                sources: c.sources.to_string(),
                paid: c.paid.to_string(),
                queued: c.queued.to_string(),
                visible: c.visible.into_iter().map(line).collect(),
            })
        };
        let report = Report {
            current: Envelope {
                totals: Wire::new(kind, genesis, query, generation, epoch, ledger.totals),
                visible: ledger.visible.into_iter().map(line).collect(),
            },
            missed: ledger.at_miss.into_iter().map(snapshot).collect::<io::Result<_>>()?,
            locked: ledger.at_lock.into_iter().map(snapshot).collect::<io::Result<_>>()?,
            count: credits.count.to_string(),
            paid: credits.paid.map(|v| v.to_string()),
            queued: credits.queued.map(|v| v.to_string()),
            rows: credits
                .visible
                .into_iter()
                .map(|r| {
                    let c = r.credit;
                    let purpose = match c.purpose {
                        ServicePurpose::Delivery(i) => Purpose::Delivery(i),
                        ServicePurpose::Judgment => Purpose::Judgment,
                        ServicePurpose::Refund => Purpose::Refund,
                    };
                    Row {
                        source: c.source,
                        block: c.block,
                        recipient: c.recipient,
                        purpose,
                        amount: c.amount.to_string(),
                        drain: r
                            .drain
                            .into_iter()
                            .map(|o| Output {
                                block: o.block,
                                transaction: o.transaction,
                                index: o.index.into_iter().collect(),
                                value: o.value.to_string(),
                            })
                            .collect(),
                    }
                })
                .collect(),
        };
        Ok(report)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available || !reply.found || reply.view_json.len() > BYTES || [genesis, root].contains(&Hash64::default()) {
            return Err(bad());
        }
        let w: Report = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        Self::checked(w, CREDITS_VIEW, reply.now_daa, genesis, query, root)
    }

    fn checked(w: Report, kind: &str, daa: u64, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        let current = LedgerObservation::checked(w.current, kind, daa, genesis, query, root)?;
        let (current, missed, locked) = if let Some(lock) = single(w.locked)? {
            let v = LockObservation::check(current, lock, w.missed)?;
            (v.current, v.missed, Some(v.lock))
        } else {
            let missed = single(w.missed)?.map(|s| s.against(&current)).transpose()?;
            (current, missed, None)
        };
        let count: u64 = decimal(&w.count)?;
        let amounts = |v: [String; 3]| -> io::Result<[u128; 3]> { Ok([decimal(&v[0])?, decimal(&v[1])?, decimal(&v[2])?]) };
        let paid = amounts(w.paid)?;
        let queued = amounts(w.queued)?;
        if count < current.totals.sources
            || w.rows.len() as u64 != count.min(DISPLAYED_FILINGS as u64)
            || paid.into_iter().try_fold(0u128, u128::checked_add) != Some(current.totals.paid)
            || queued.into_iter().try_fold(0u128, u128::checked_add) != Some(current.totals.queued)
        {
            return Err(bad());
        }
        let mut visible = Vec::new();
        for r in w.rows {
            let purpose = match r.purpose {
                Purpose::Delivery(i) => ServicePurpose::Delivery(i),
                Purpose::Judgment => ServicePurpose::Judgment,
                Purpose::Refund => ServicePurpose::Refund,
            };
            let credit =
                ServiceCredit { source: r.source, block: r.block, recipient: r.recipient, purpose, amount: decimal(&r.amount)? };
            let drain = match single(r.drain)? {
                None => None,
                Some(o) => Some(CourtDrainV3 {
                    block: o.block,
                    transaction: o.transaction,
                    index: single(o.index)?,
                    value: decimal(&o.value)?,
                }),
            };
            visible.push(CourtLegV3 { credit, drain });
        }
        let credits = CourtCreditsV3 { count, paid, queued, visible };
        check(&credits, &current)?;
        Ok(Self { current, missed, locked, credits })
    }
}

fn check(details: &CourtCreditsV3, now: &LedgerObservation) -> io::Result<()> {
    let mut rest = [details.queued, details.paid];
    let mut sources = now.visible.iter();
    let mut current = None;
    let mut balance = [0u64; 2];
    let mut previous = None;
    let mut drains = BTreeMap::new();
    let mut outputs = BTreeMap::new();
    let mut blocks = BTreeMap::new();
    let mut transactions = BTreeMap::new();
    for row in &details.visible {
        let c = row.credit;
        if c.amount == 0 || [c.block, c.recipient, c.source].contains(&Hash64::default()) {
            return Err(bad());
        }
        if current != Some(c.source) {
            let src = sources.next().ok_or_else(bad)?;
            if balance != [0, 0] || src.source != c.source {
                return Err(bad());
            }
            balance = [src.queued, src.paid];
            previous = None;
            current = Some(c.source);
        }
        let ordered = match (previous, c.purpose) {
            (None, ServicePurpose::Delivery(0)) => true,
            (Some(ServicePurpose::Delivery(i)), ServicePurpose::Delivery(j)) => i.checked_add(1) == Some(j),
            (Some(i), j) => i < j,
            _ => false,
        };
        if !ordered {
            return Err(bad());
        }
        previous = Some(c.purpose);
        let side = usize::from(row.drain.is_some());
        balance[side] = balance[side].checked_sub(c.amount).ok_or_else(bad)?;
        let col = &mut rest[side][c.purpose.column()];
        *col = col.checked_sub(c.amount.into()).ok_or_else(bad)?;
        if let Some(o) = row.drain {
            if [o.block, o.transaction].contains(&Hash64::default())
                || o.block == c.block
                || blocks
                    .insert(o.block, (o.transaction, o.index.is_some()))
                    .is_some_and(|pair| pair != (o.transaction, o.index.is_some()))
                || transactions.insert(o.transaction, o.block).is_some_and(|block| block != o.block)
            {
                return Err(bad());
            }
            if let Some(i) = o.index
                && outputs.insert((o.transaction, i), c.recipient).is_some_and(|owner| owner != c.recipient)
            {
                return Err(bad());
            }
            let (original, left) = drains.entry((o.block, c.recipient)).or_insert((o, o.value));
            if *original != o {
                return Err(bad());
            }
            *left = left.checked_sub(c.amount).ok_or_else(bad)?;
        }
    }
    let unseen = details.count.checked_sub(details.visible.len() as u64).ok_or_else(bad)?;
    let n = rest.into_iter().flatten().try_fold(0u128, u128::checked_add).ok_or_else(bad)?;
    if n < u128::from(unseen)
        || n > u128::from(unseen) * u128::from(u64::MAX)
        || unseen == 0 && (balance != [0, 0] || sources.next().is_some())
    {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_output_cannot_fund_more_than_its_value_or_swap_delivery_and_refund() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let totals = CourtServicePaymentsV3 { committed_root: h(4), parent_daa: 12, sources: 1, paid: 15, queued: 0 };
        let line = CourtSourcePaymentV3 { source: h(5), paid: 15, queued: 0 };
        let drain = CourtDrainV3 { block: h(9), transaction: h(10), index: Some(4), value: 20 };
        let first = ServiceCredit { source: h(5), block: h(7), recipient: h(8), purpose: ServicePurpose::Delivery(0), amount: 5 };
        let second = ServiceCredit { purpose: ServicePurpose::Refund, amount: 10, ..first };
        let data = CourtCreditsV3 {
            count: 2,
            paid: [5, 0, 10],
            queued: [0; 3],
            visible: vec![CourtLegV3 { credit: first, drain: Some(drain) }, CourtLegV3 { credit: second, drain: Some(drain) }],
        };
        let encode = |credits| {
            CreditObservation::encode(
                h(6),
                q,
                4,
                5,
                CourtServiceLedgerV3 {
                    booked_services: None,
                    failure_batch: None,
                    reporter: None,
                    inventory: None,
                    totals,
                    visible: vec![line],
                    at_miss: None,
                    at_lock: None,
                    credits: Some(credits),
                },
            )
        };
        let reply = encode(data.clone()).unwrap();
        assert_eq!(CreditObservation::decode(&reply, h(6), q, h(4)).unwrap().credits, data);
        let mut wrong = data.clone();
        wrong.visible.reverse();
        assert!(encode(wrong).is_err());
        let mut wrong = data.clone();
        wrong.visible[1].credit.recipient = h(99);
        assert!(encode(wrong).is_err());
        let mut wrong = data.clone();
        wrong.visible[1].drain.as_mut().unwrap().index = None;
        assert!(encode(wrong).is_err());
        let mut short = data;
        for r in &mut short.visible {
            r.drain.as_mut().unwrap().index = None;
        }
        assert!(encode(short.clone()).is_ok());
        for r in &mut short.visible {
            r.drain.as_mut().unwrap().value = 14;
        }
        assert!(encode(short).is_err());
    }
}
