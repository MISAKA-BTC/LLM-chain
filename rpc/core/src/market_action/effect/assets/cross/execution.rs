//! A continuous fill belongs to the incoming order. The maker mirror
//! authenticates the same event. It never creates a second credit.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(in super::super) struct Execution {
    pub(in super::super) priorities: BTreeMap<Hash64, u64>,
    credits: BTreeMap<Hash64, Vec<(Hash64, u128)>>,
    last: Option<u64>,
}

impl Execution {
    pub(in super::super) fn read(
        orders: &BTreeMap<Hash64, Order>,
        book: &Book,
        profile: Option<Profile>,
        block: Hash64,
    ) -> Option<Self> {
        let mut plan = Self::default();
        let mut mirror = BTreeMap::new();
        let mut incoming = BTreeMap::new();
        let mut used = BTreeSet::new();
        for (&id, o) in orders {
            let Side::Limit { period: CONTINUOUS, buy, tick, .. } = o.side else { continue };
            let row = book.0.get(&id)?;
            let priority = row["priority"].as_u64()?;
            if !used.insert(priority) || row["buy"] != buy || row["model"] != json!(o.model) || profile?.listing.is_none() {
                return None;
            }
            plan.priorities.insert(id, priority);
            for f in fills(row, id, block)? {
                let group = if f.taker == id { &mut incoming } else { &mut mirror };
                if (buy && f.tick > tick)
                    || (!buy && f.tick < tick)
                    || group.len() >= MAX_TRANSFERS
                    || group.insert((f.trade_sequence, f.trade_index), f).is_some()
                {
                    return None;
                }
            }
        }
        for (key, f) in incoming {
            let taker = book.0.get(&f.taker)?;
            let buying = taker["buy"].as_bool()?;
            let owner = account(taker)?;
            let buyer = if orders.contains_key(&f.maker) {
                // Both signed packets are present. Match the complete event,
                // including the ID of the taker, its price and its exact lots.
                let maker = book.0.get(&f.maker)?;
                let counterparty = account(maker)?;
                if mirror.remove(&key)? != f
                    || maker["buy"].as_bool()? == buying
                    || counterparty == owner
                    || maker["model"] != taker["model"]
                    || plan.priorities.get(&f.maker)? >= &f.trade_sequence
                {
                    return None;
                }
                if buying { owner } else { counterparty }
            } else if buying {
                // The older sell was debited at reservation. checked_auction_order
                // verified both trade rows when projecting this incoming bid.
                owner
            } else {
                let maker = book.0.get(&f.maker)?;
                let buyer = account(maker)?;
                if maker["orderId"] != json!(f.maker)
                    || maker["buy"] != true
                    || buyer == owner
                    || maker["model"] != taker["model"]
                    || maker["tick"] != f.tick
                    || maker["priority"].as_u64()? >= f.trade_sequence
                    || maker["fillsTruncated"] == true
                    || !matches!(maker["status"].as_str(), Some("partial" | "filled"))
                {
                    return None;
                }
                // Older fills can be from unrelated blocks. Only the exact
                // current leg may be credited to a projected wallet.
                let mut legs = maker["tradeLinks"]
                    .as_array()?
                    .iter()
                    .filter(|r| r["tradeSequence"] == f.trade_sequence && r["tradeIndex"] == f.trade_index);
                if serde_json::from_value::<Fill>(legs.next()?.clone()).ok()? != f || legs.next().is_some() {
                    return None;
                }
                buyer
            };
            let amount = u128::from(f.lots).checked_mul(profile?.lot_atoms)?;
            plan.credits.entry(f.taker).or_default().push((buyer, amount));
        }
        mirror.is_empty().then_some(plan)
    }

    pub(in super::super) fn credits_wallet(&self, id: Hash64, wallet: Hash64) -> bool {
        self.credits.get(&id).is_some_and(|legs| legs.iter().any(|(buyer, _)| *buyer == wallet))
    }

    pub(in super::super) fn apply(&mut self, id: Hash64, balances: &mut Balances) -> Option<()> {
        Self::credit(&self.take(id)?, balances)
    }

    pub(in super::super) fn take(&mut self, id: Hash64) -> Option<Vec<(Hash64, u128)>> {
        if let Some(&priority) = self.priorities.get(&id) {
            if self.last.is_some_and(|last| last >= priority) {
                return None;
            }
            self.last = Some(priority);
        }
        Some(self.credits.remove(&id).unwrap_or_default())
    }

    pub(in super::super) fn credit(legs: &[(Hash64, u128)], balances: &mut Balances) -> Option<()> {
        for &(buyer, amount) in legs {
            if let Some(wallet) = balances.wallet(buyer) {
                *wallet = wallet.checked_add(amount)?;
            }
        }
        Some(())
    }

    pub(in super::super) fn finished(&self) -> bool {
        self.credits.is_empty()
    }
}

fn account(row: &Value) -> Option<Hash64> {
    let owner: Hash64 = serde_json::from_value(row["owner"].clone()).ok()?;
    (owner != Hash64::default()).then_some(owner)
}
