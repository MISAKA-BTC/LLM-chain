//! A funded bid can be accepted as a native transaction without opening
//! an order. Read its exact funded refund in the selected post-state.
//! This is historical queue evidence, never delivery or a spendable UTXO.
use super::*;
use std::collections::BTreeMap;
use kaspa_consensus_core::palw_state_v2::{PALW_V2_MAX_PENDING_PAYOUTS, PalwPayoutV2, palw_model_refund_payout_key_v1};
use serde_json::{Value, json};

pub mod payment;
pub mod trade;
pub mod origin;

pub const VIEW: &str = "moe3-funded-refund-v1";
pub(super) const FORMAT: &str = "moe3-funded-refund-checkpoint-v1";

// Existing MOE3 v1 auxiliary layout. A deferred key is blue score (BE)
// followed by the full carrier ID. Do not infer the score from DAA.
const TABLE: u8 = 212;
const PREFIX: &[u8] = b"MOE3/funded-refund/v1/";
const COUNT: &[u8] = b"MOE3/funded-refund-count/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Queue {
    Absent,
    Coinbase(PalwPayoutV2),
    Deferred(u64, PalwPayoutV2),
}

// Recover every requested bid in a single bounded pass over the deferred
// journal. Never allocate according to a count supplied by a remote reader.
fn locate_many<'a>(
    pending: impl Iterator<Item = (Hash64, Option<PalwPayoutV2>)>,
    count: Option<&[u8]>,
    rows: impl Iterator<Item = (&'a [u8], &'a [u8])>,
) -> io::Result<BTreeMap<Hash64, Queue>> {
    let expected = match count {
        Some(raw) => {
            let n = borsh::from_slice::<u32>(raw)? as usize;
            if !(1..=PALW_V2_MAX_PENDING_PAYOUTS).contains(&n) {
                return Err(InvalidInput.into());
            }
            n
        }
        None => 0,
    };
    let mut found = BTreeMap::new();
    for (id, row) in pending {
        if found.len() >= effect::MAX_TRANSFERS || found.insert(id, row.map_or(Queue::Absent, Queue::Coinbase)).is_some() {
            return Err(InvalidInput.into());
        }
    }
    let mut seen = 0;
    for (key, value) in rows {
        let suffix = key.strip_prefix(PREFIX).ok_or(InvalidInput)?;
        if suffix.len() != 72 || seen >= expected {
            return Err(InvalidInput.into());
        }
        seen += 1;
        let id = Hash64::from_bytes(suffix[8..].try_into().map_err(|_| InvalidInput)?);
        let Some(slot) = found.get_mut(&id) else { continue };
        if *slot != Queue::Absent {
            return Err(InvalidInput.into());
        }
        let score = u64::from_be_bytes(suffix[..8].try_into().map_err(|_| InvalidInput)?);
        *slot = Queue::Deferred(score, borsh::from_slice(value)?);
    }
    if seen != expected {
        return Err(InvalidInput.into());
    }
    Ok(found)
}

#[cfg(test)]
fn locate<'a>(
    transaction: Hash64,
    pending: Option<PalwPayoutV2>,
    count: Option<&[u8]>,
    rows: impl Iterator<Item = (&'a [u8], &'a [u8])>,
) -> io::Result<Queue> {
    Ok(locate_many(std::iter::once((transaction, pending)), count, rows)?[&transaction])
}

fn selected_queue(state: &PalwChainStateV2, transaction: Hash64) -> io::Result<Option<Queue>> {
    Ok(selected_queues(state, std::iter::once(transaction))?.map(|m| m[&transaction]))
}

fn selected_queues(state: &PalwChainStateV2, ids: impl Iterator<Item = Hash64>) -> io::Result<Option<BTreeMap<Hash64, Queue>>> {
    let Some(route) = state.kernel_route_state_v1() else { return Ok(None) };
    let queue = locate_many(
        ids.map(|id| (id, state.pending_payout(&palw_model_refund_payout_key_v1(&id)).copied())),
        route.aux.get(&(TABLE, COUNT.to_vec())).map(Vec::as_slice),
        route
            .aux
            .range((TABLE, PREFIX.to_vec())..)
            .take_while(|((table, k), _)| *table == TABLE && k.starts_with(PREFIX))
            .map(|((_, k), v)| (k.as_slice(), v.as_slice())),
    )?;
    Ok(Some(queue))
}

#[derive(Clone, Copy)]
pub struct Rows {
    block: Hash64,
    root: Hash64,
    blue: u64,
    transaction: Hash64,
    order: Order,
    queue: Queue,
}

impl Rows {
    #[cfg(test)]
    pub(super) fn fixture(block: Hash64, root: Hash64, transaction: Hash64, order: Order, due: Option<(Hash64, u64)>) -> Self {
        let queue = due.map_or(Queue::Absent, |(payload, amount)| Queue::Coinbase(PalwPayoutV2 { payload, amount }));
        Self { block, root, blue: 18, transaction, order, queue }
    }

    pub(super) fn group(state: &PalwChainStateV2, orders: &BTreeMap<Hash64, Order>) -> io::Result<BTreeMap<Hash64, Self>> {
        let mut bids = orders.iter().filter_map(|(&id, &order)| bid(order).ok().map(|_| id)).peekable();
        if bids.peek().is_none() { return Ok(BTreeMap::new()); }
        let Some(queues) = selected_queues(state, bids)? else { return Ok(BTreeMap::new()) };
        let point = state.last_point().ok_or(InvalidInput)?;
        let root = state.state_root();
        Ok(queues.into_iter().map(|(transaction, queue)| (transaction, Self {
            block: point.block, root, blue: point.blue_score, transaction, order: orders[&transaction], queue,
        })).collect())
    }

    // Both order indexes must separately certify that no placement exists.
    // A cancelled bid may also release its entire deposit under this key.
    pub(super) fn exclusion(&self, after: &Self, payer: Hash64, order: Order, id: Hash64, point: effect::AssetPoint) -> Option<Value> {
        if self.transaction != id || after.transaction != id || self.order != order || after.order != order
            || self.root != point.before_root || after.root != point.after_root
            || after.block != point.accepting || self.block == after.block || self.queue != Queue::Absent
        {
            return None;
        }
        let (stage, row) = match after.queue {
            Queue::Coinbase(row) => ("coinbaseQueue", row),
            Queue::Deferred(blue, row) if blue == after.blue => ("deferred", row),
            _ => return None,
        };
        let (lots, tick) = bid(order).ok()?;
        if row.payload != payer || row.amount == 0 || order.side.deposit()?.0 != row.amount {
            return None;
        }
        // Identity, signer and roots are already bound by the enclosing
        // ordered writer and the private query. Keep the 64-row page bounded.
        Some(json!({"stage":stage, "lots":lots.to_string(), "tick":tick.to_string(), "sompi":row.amount.to_string()}))
    }

    pub fn read(state: &PalwChainStateV2, transaction: Hash64, order: Order) -> io::Result<Option<Self>> {
        if !matches!(order.side, Side::Limit { buy: true, .. } | Side::Replace { buy: true, .. }) {
            return Ok(None);
        }
        let Some(queue) = selected_queue(state, transaction)? else { return Ok(None) };
        let point = state.last_point().ok_or(InvalidInput)?;
        Ok(Some(Self { block: point.block, root: state.state_root(), blue: point.blue_score, transaction, order, queue }))
    }

    pub fn attach(
        before: Option<Self>,
        after: Option<Self>,
        point: effect::AssetPoint,
        signer: Hash64,
        report: &mut Value,
    ) -> io::Result<()> {
        let (Some(a), Some(b)) = (before, after) else { return Ok(()) };
        if a.transaction != point.transaction
            || b.transaction != point.transaction
            || a.order != b.order
            || b.block != point.accepting
            || a.block == b.block
            || a.root != point.before_root
            || b.root != point.after_root
        {
            return Err(InvalidInput.into());
        }
        let usage = &report["nonceUse"];
        let skipped = usage["consumed"] == false
            || usage["orderedWriters"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|w| w["transaction"] == json!(point.transaction) && w["applied"] == false));
        if !skipped {
            return Ok(());
        }
        if a.queue != Queue::Absent || !report["assetEffect"].is_null() || usage["consumed"] == true {
            return Err(InvalidInput.into());
        }
        let (stage, row) = match b.queue {
            Queue::Absent => return Ok(()),
            Queue::Coinbase(row) => ("coinbaseQueue", row),
            Queue::Deferred(score, row) if score == b.blue => ("deferred", row),
            _ => return Err(InvalidInput.into()),
        };
        let (lots, tick) = bid(b.order)?;
        let doc = json!({"lots":lots.to_string(),"tick":tick.to_string(),"transaction":b.transaction,"recipient":row.payload,
            "payoutKey":palw_model_refund_payout_key_v1(&b.transaction),"sompi":row.amount.to_string(),
            "accepting":b.block,"root":b.root,"stage":stage});
        check(&doc, b.order, signer, point.transaction, b.block, b.root)?;
        report["fundedRefund"] = doc;
        Ok(())
    }
}

fn bid(order: Order) -> io::Result<(u64, u32)> {
    match order.side {
        Side::Limit { buy: true, lots, tick, .. } | Side::Replace { buy: true, lots, tick, .. } if order.bond.is_none() => {
            Ok((lots, tick))
        }
        _ => Err(InvalidInput.into()),
    }
}

pub(super) fn check(
    doc: &Value,
    order: Order,
    signer: Hash64,
    transaction: Hash64,
    accepting: Hash64,
    root: Hash64,
) -> io::Result<()> {
    let (amount, _) = order.side.deposit().ok_or(InvalidInput)?;
    let (lots, tick) = bid(order)?;
    if amount == 0
        || signer == Hash64::default()
        || transaction == Hash64::default()
        || !matches!(doc["stage"].as_str(), Some("deferred" | "coinbaseQueue"))
        || *doc
            != json!({"lots":lots.to_string(),"tick":tick.to_string(),"transaction":transaction,"recipient":signer,"payoutKey":palw_model_refund_payout_key_v1(&transaction),
            "sompi":amount.to_string(),"accepting":accepting,"root":root,"stage":doc["stage"]})
    {
        return Err(InvalidInput.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn refund_journal_and_pending_payout_are_mutually_exclusive() {
        let value = PalwPayoutV2 { payload: h(2), amount: 10_000 };
        let key = [PREFIX, &19u64.to_be_bytes(), h(1).as_byte_slice()].concat();
        let bytes = borsh::to_vec(&value).unwrap();
        let one = 1u32.to_le_bytes();
        let rows = || std::iter::once((key.as_slice(), bytes.as_slice()));
        let bids = [(h(1), None), (h(2), Some(value)), (h(3), None)];
        let all = locate_many(bids.into_iter(), Some(&one), rows()).unwrap();
        assert_eq!(all[&h(1)], Queue::Deferred(19, value));
        assert_eq!(all[&h(2)], Queue::Coinbase(value));
        assert_eq!(all[&h(3)], Queue::Absent);
        assert!(locate_many([(h(1), None), (h(1), None)].into_iter(), Some(&one), rows()).is_err());
        assert_eq!(locate(h(1), None, Some(&one), rows()).unwrap(), Queue::Deferred(19, value));
        assert_eq!(locate(h(1), Some(value), None, std::iter::empty()).unwrap(), Queue::Coinbase(value));
        assert_eq!(locate(h(3), None, Some(&one), rows()).unwrap(), Queue::Absent);
        assert!(locate(h(1), Some(value), Some(&one), rows()).is_err());
        assert!(locate(h(1), None, None, rows()).is_err());
        assert!(locate(h(1), None, Some(&one), std::iter::empty()).is_err());
        assert!(locate(h(1), None, Some(&2u32.to_le_bytes()), rows().chain(rows())).is_err());
    }

    #[test]
    fn skipped_bid_needs_a_new_exact_obligation_at_the_accepted_score() {
        let point = effect::AssetPoint {
            transaction: h(1),
            signed_hash: h(3),
            source: h(4),
            source_index: 1,
            accepting: h(5),
            committed_by: h(6),
            before_root: h(7),
            after_root: h(8),
            daa: 88,
        };
        let order = Order {
            genesis: h(9),
            model: h(10),
            bond: None,
            deadline: 87,
            side: Side::Limit { buy: true, period: 1, lots: 5, tick: 20, max_fee: 90, expires_ms: 1, nonce: 23 },
        };
        let value = PalwPayoutV2 { payload: h(2), amount: 10_000 };
        let read = |old, new, used| {
            let left = Rows { block: h(4), root: h(7), blue: 18, transaction: h(1), order, queue: old };
            let right = Rows { block: h(5), root: h(8), blue: 19, transaction: h(1), order, queue: new };
            let mut report = json!({"nonceUse":{"consumed":used},"assetEffect":null});
            Rows::attach(Some(left), Some(right), point, h(2), &mut report).map(|_| report["fundedRefund"].clone())
        };
        let q = Queue::Coinbase(value);
        assert_eq!(read(Queue::Absent, q, false).unwrap()["sompi"], "10000");
        assert_eq!(read(Queue::Absent, Queue::Deferred(19, value), false).unwrap()["stage"], "deferred");
        assert!(read(Queue::Absent, q, true).unwrap().is_null());
        assert!(read(Queue::Absent, Queue::Absent, false).unwrap().is_null());
        for bad in [
            Queue::Deferred(88, value),
            Queue::Coinbase(PalwPayoutV2 { amount: 1, ..value }),
            Queue::Coinbase(PalwPayoutV2 { payload: h(11), ..value }),
        ] {
            assert!(read(Queue::Absent, bad, false).is_err());
        }
        assert!(read(Queue::Deferred(18, value), q, false).is_err());
    }
}
