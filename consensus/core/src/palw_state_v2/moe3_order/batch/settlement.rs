//! Read one newly enqueued market payment. No new state, write format or
//! spend authority. One seller can have several orders in the same payment.
use super::*;
use borsh::{BorshDeserialize, BorshSerialize};
mod auction;

const BAD: PalwStateV2Error = DeltaMismatch("market payment not uniquely bound to the selected move");

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Leg {
    Auction,
    Continuous { taker: Hash64 },
    Improvement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Item {
    /// Sale order or price-improving maker. For self-prevention this
    /// is the incoming bid itself, distinct from all matching makers.
    pub order: Hash64,
    pub lots: u64,
    /// Gross seller consideration before seller fees, or returned cash.
    pub gross: u64,
}

pub(super) struct Details {
    pub(super) model: Hash64,
    pub(super) owner: Hash64,
    pub(super) event: Hash64,
    pub(super) amount: u64,
    pub(super) items: Vec<Item>,
    pub(super) from: usize,
    pub(super) until: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Payment {
    pub block: Hash64,
    pub daa: u64,
    pub leg: Leg,
    pub model: Hash64,
    pub event: Hash64,
    pub key: Hash64,
    /// None for receipt-bound payments, where an ordinal is not an input.
    pub move_index: Option<u32>,
    pub row: PalwPayoutV2,
    pub items: Vec<Item>,
}

impl Leg {
    fn key(self, block: Hash64, daa: u64, event: Hash64, model: Hash64, owner: Hash64, ordinal: Option<u32>) -> Option<Hash64> {
        if let Some(i) = ordinal {
            let (holder, label): (_, &[u8]) = match self {
                Self::Auction => (owner, b"moe3-batch-sell"),
                Self::Continuous { .. } => (owner, b"moe3-clob-sell"),
                Self::Improvement => (event, b"moe3-clob-improvement"),
            };
            return Some(model_payout_key(daa, i, &model, &holder, label));
        }
        let leg = match self {
            Self::Auction => SellerLeg::Auction { receipt: event },
            Self::Continuous { taker } => SellerLeg::Continuous { block, taker },
            Self::Improvement => return None,
        };
        Some(leg.payout_key(model, owner))
    }
}

impl Payment {
    /// Wire consistency only. The reader must also bind the event, original
    /// contract, totals and two committed states before following this key.
    pub fn matches(&self, order: Hash64) -> bool {
        if [self.block, self.model, self.event, self.row.payload, order].contains(&Hash64::default())
            || self.row.amount == 0
            || self.items.is_empty()
            || self.items.len() > PALW_V2_MAX_PENDING_PAYOUTS / 4 + 1
            || self.leg.key(self.block, self.daa, self.event, self.model, self.row.payload, self.move_index) != Some(self.key)
        {
            return false;
        }
        let mut ids = BTreeSet::new();
        let sum = self.items.iter().try_fold(0u64, |sum, item| {
            if item.order == Hash64::default() || item.lots == 0 || item.gross == 0 || !ids.insert(item.order) {
                return None;
            }
            sum.checked_add(item.gross)
        });
        match self.leg {
            Leg::Improvement => self.event == order && sum == Some(self.row.amount),
            Leg::Auction | Leg::Continuous { .. } => {
                !matches!(self.leg, Leg::Continuous { taker } if taker != self.event)
                    && ids.contains(&order)
                    && sum.is_some_and(|total| total >= self.row.amount)
            }
        }
    }
}

// The old queue did not persist the move counter. Every preceding successful
// move journals at least one row (including migrations and empty matches).
// Search that finite prefix only, and require the key to be newly written
// exactly once within this move. No inference from the transaction index.
fn identify(
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
    leg: Leg,
    d: &Details,
    receipt_scheme: bool,
) -> Result<(Hash64, Option<u32>), PalwStateV2Error> {
    let range = entries.get(d.from..d.until).ok_or(BAD)?;
    let wanted = PalwPayoutV2 { payload: d.owner, amount: d.amount };
    let mut candidates = BTreeSet::new();
    for entry in range {
        if let PalwDeltaEntryV2::Payout { key, old: None, new: Some(row) } = entry
            && *row == wanted
            && (!candidates.insert(*key) || candidates.len() > PALW_V2_MAX_PENDING_PAYOUTS)
        {
            return Err(BAD);
        }
    }
    if candidates.is_empty() {
        return Err(BAD);
    }
    let mut found = None;
    let mut check = |index| {
        let key = leg.key(point.block, point.daa_score, d.event, d.model, d.owner, index).ok_or(BAD)?;
        if candidates.contains(&key) && found.replace((key, index)).is_some() {
            return Err(BAD);
        }
        Ok(())
    };
    if receipt_scheme && leg != Leg::Improvement {
        check(None)?;
    } else {
        for i in 0..u32::try_from(d.until).map_err(|_| BAD)? {
            check(Some(i))?;
        }
    }
    let (key, index) = found.ok_or(BAD)?;
    if entries.iter().filter(|e| matches!(e, PalwDeltaEntryV2::Payout {key: id,..} if *id == key)).count() != 1 {
        return Err(BAD);
    }
    Ok((key, index))
}

impl PalwChainStateV2 {
    pub fn market_payment_origin(
        &self,
        profile: Profile,
        parent: Hash64,
        delta: &PalwStateDeltaV2,
        order: Hash64,
        leg: Leg,
    ) -> Result<Payment, PalwStateV2Error> {
        let point = delta.point;
        let mut points = delta.entries.iter().filter_map(|entry| match entry {
            PalwDeltaEntryV2::LastPoint { old, new } => Some((old.as_ref().map(|v| v.block), *new)),
            _ => None,
        });
        if self.last_point() != Some(&point)
            || parent == point.block
            || points.next() != Some((Some(parent), Some(point)))
            || points.next().is_some()
            || point.daa_score < profile.activation_daa
        {
            return Err(BAD);
        }
        self.checked_auction_order(profile, order)?;
        let receipt_scheme = seller::selected(self, profile)?;
        let d = match leg {
            Leg::Auction => auction::sale(self, profile, delta, order)?,
            Leg::Continuous { taker } => venue::settlement::trade(self, profile, delta, order, taker, false)?,
            Leg::Improvement => venue::settlement::trade(self, profile, delta, order, order, true)?,
        };
        let (key, move_index) = identify(point, &delta.entries, leg, &d, receipt_scheme)?;
        let payment = Payment {
            block: point.block,
            daa: point.daa_score,
            leg,
            model: d.model,
            event: d.event,
            key,
            move_index,
            row: PalwPayoutV2 { payload: d.owner, amount: d.amount },
            items: d.items,
        };
        if self.pending_payout(&key) != Some(&payment.row) || !payment.matches(order) {
            return Err(BAD);
        }
        Ok(payment)
    }

    /// A former pending row (even for the same amount and owner) cannot be
    /// reattributed to this block. A fresh incoming order / clearing must
    /// also be absent from the parent.
    pub fn check_market_payment_parent(&self, profile: Profile, payment: &Payment) -> Result<(), PalwStateV2Error> {
        if self.pending_payout(&payment.key).is_some() {
            return Err(BAD);
        }
        match payment.leg {
            Leg::Auction => {
                let route = self.kernel_route.as_ref().ok_or(BAD)?;
                if route.aux.contains_key(&(TABLE, index(CLOSE, payment.event)))
                    || payment.items.iter().any(|i| route.aux.contains_key(&(TABLE, index(FILL, i.order))))
                {
                    return Err(BAD);
                }
            }
            _ if self.checked_auction_order(profile, payment.event)?["status"] != "not-found" => return Err(BAD),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seller_move_requires_one_new_matching_row_and_the_selected_key_scheme() {
        let h = Hash64::from_u64_word;
        let point = PalwBlockContextV2 { block: h(1), daa_score: 5, blue_score: 7, subsidy: 0 };
        let mut d = Details {
            owner: h(2),
            model: h(3),
            event: h(4),
            amount: 95,
            items: vec![Item { order: h(6), lots: 1, gross: 100 }],
            from: 0,
            until: 1,
        };
        let row = PalwPayoutV2 { payload: d.owner, amount: d.amount };
        let entry = |ordinal, old| PalwDeltaEntryV2::Payout {
            key: Leg::Auction.key(point.block, point.daa_score, h(4), h(3), h(2), ordinal).unwrap(),
            old,
            new: Some(row),
        };
        assert_eq!(identify(point, &[entry(None, None)], Leg::Auction, &d, true).unwrap().1, None);
        assert!(identify(point, &[entry(None, None)], Leg::Auction, &d, false).is_err());
        assert!(identify(point, &[entry(Some(0), None)], Leg::Auction, &d, true).is_err());
        assert!(identify(point, &[entry(Some(0), Some(row))], Leg::Auction, &d, false).is_err());
        assert_eq!(identify(point, &[entry(Some(0), None)], Leg::Auction, &d, false).unwrap().1, Some(0));
        d.until = 2;
        assert!(identify(point, &[entry(Some(0), None), entry(Some(1), None)], Leg::Auction, &d, false).is_err());
        d.from = 1;
        assert!(identify(point, &[entry(Some(1), None), entry(Some(1), None)], Leg::Auction, &d, false).is_err());
    }
}
