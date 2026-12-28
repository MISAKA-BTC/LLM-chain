//! Only indexed rows from the two authenticated states. An auction CANCEL
//! stores no amount, but its exact OPEN predecessor still binds the release.
use super::*;
use kaspa_consensus_core::{
    palw_model_market_v1::moe3::auction::{Assets, Limit, Side as Direction},
    palw_state_v2::moe3_order::batch::venue::CONTINUOUS,
};

#[derive(Default)]
pub(super) struct Book(pub(super) BTreeMap<Hash64, Value>);

impl Book {
    pub(super) fn read(state: &PalwChainStateV2, profile: Option<Profile>, candidates: &BTreeMap<Hash64, Order>) -> Self {
        let mut rows = Self::default();
        let Some(profile) = profile else { return rows };
        for (&id, order) in candidates {
            let (new, old) = match order.side {
                Side::Limit { .. } => (Some(id), None),
                Side::Cancel { target, .. } => (None, Some(target)),
                Side::Replace { target, .. } => (Some(id), Some(target)),
                _ => continue,
            };
            for key in [new, old].into_iter().flatten() {
                if rows.0.contains_key(&key) {
                    continue;
                }
                if let Ok(mut row) = state.checked_auction_order(profile, key) {
                    // checked_auction_order validated both trade indexes. Retain
                    // only the cumulative fields, never a partial list of fills.
                    compact_fills(&mut row, key);
                    rows.0.insert(key, row);
                }
            }
        }
        rows
    }

    pub(super) fn taker_only(&self, id: Hash64, block: Hash64) -> bool {
        self.0.get(&id).is_some_and(|row| row["takerOnlyBlock"] == json!(block))
    }

    pub(super) fn change(
        &self,
        after: &Self,
        profile: Option<Profile>,
        payer: Hash64,
        o: Order,
        id: Hash64,
        p: AssetPoint,
    ) -> Option<Amounts> {
        let book = profile?;
        if o.bond.is_some() || p.daa > o.deadline || p.daa < book.activation_daa {
            return None;
        }
        let mut a = Amounts::default();
        if let Side::Cancel { target, period, .. } | Side::Replace { target, period, .. } = o.side {
            if target == id {
                return None;
            }
            let old = self.0.get(&target)?;
            let cancelled = after.0.get(&target)?;
            let held = holding(old, book, target, o.model, payer, period)?;
            let buy = old["buy"].as_bool()?;
            if held == Assets::default()
                || cancelled["orderId"] != json!(target)
                || cancelled["status"] != "cancelled"
                || cancelled["cancelBlock"] != json!(p.accepting)
                || cancelled["cancelTransaction"] != json!(id)
                || cancelled["heldSompi"] != 0
                || cancelled["heldAtoms"] != "0"
                || cancelled["remainingLots"] != 0
                || matches!(o.side, Side::Replace { buy: new, .. } if new != buy || book.listing.is_none() || period == CONTINUOUS)
            {
                return None;
            }
            if period == CONTINUOUS {
                // Continuous cancellations run before new limits. The legacy
                // cumulative cash includes earlier price improvements.
                if [
                    "model",
                    "owner",
                    "buy",
                    "tick",
                    "lots",
                    "lotAtoms",
                    "filledLots",
                    "unfilledLots",
                    "priority",
                    "priceImprovementSompi",
                    "grossSompi",
                ]
                .iter()
                .any(|&k| old[k] != cancelled[k])
                    || cancelled["releasedSompi"].as_u64()? != old["releasedSompi"].as_u64()?.checked_add(held.sompi)?
                    || cancelled["releasedAtoms"] != held.atoms.to_string()
                {
                    return None;
                }
            } else if !cancelled["releasedSompi"].is_null() || !cancelled["releasedAtoms"].is_null() {
                return None;
            }
            if buy {
                a.refund = Some(held.sompi);
            } else {
                a.released = Some(held.atoms);
            }
        }
        if let Side::Limit { period, buy, lots, tick, max_fee, expires_ms, .. }
        | Side::Replace { period, buy, lots, tick, max_fee, expires_ms, .. } = o.side
        {
            if self.0.get(&id)?["status"] != "not-found" {
                return None;
            }
            let new = after.0.get(&id)?;
            if new["status"] == "self-match-prevented" {
                return prevention(new, book, o, payer, id, p);
            }
            let held = holding(new, book, id, o.model, payer, period)?;
            if new["lots"] != lots
                || new["tick"] != tick
                || new["buy"] != buy
                || (new["status"] != "filled"
                    && (new["expiresMs"] != expires_ms || new["deadlineDaa"] != o.deadline || new["maxFeeSompi"] != max_fee))
            {
                return None;
            }
            let reserved = limit(payer, buy, lots, tick).reservation(book.rules()).ok()?;
            a.filled = Some(u128::from(new["filledLots"].as_u64()?).checked_mul(book.lot_atoms)?);
            if buy {
                if o.side.deposit()?.0 != reserved.sompi {
                    return None;
                }
                a.reserved_sompi = Some(reserved.sompi);
                a.held_sompi = Some(held.sompi);
                a.improvement = Some(new["releasedSompi"].as_u64()?);
            } else {
                a.reserved_atoms = Some(reserved.atoms);
                a.held_atoms = Some(held.atoms);
            }
        }
        Some(a)
    }
}

// Continuous self-match prevention terminates the incoming limit only.
// The checked history has no pending row or deadline after termination.
// Its cumulative cash already includes the filled lots' price improvement.
fn prevention(row: &Value, book: Profile, order: Order, payer: Hash64, id: Hash64, point: AssetPoint) -> Option<Amounts> {
    let Side::Limit { buy, period: CONTINUOUS, tick, lots, .. } = order.side else { return None };
    let filled = row["filledLots"].as_u64()?;
    let unfilled = lots.checked_sub(filled)?;
    if book.listing.is_none()
        || unfilled == 0
        || row["orderId"] != json!(id)
        || row["owner"] != json!(payer)
        || row["model"] != json!(order.model)
        || row["tick"] != tick
        || row["lots"] != lots
        || row["buy"] != buy
        || row["lotAtoms"] != book.lot_atoms.to_string()
        || row["unfilledLots"] != unfilled
        || row["remainingLots"] != 0
        || row["heldSompi"] != 0
        || row["heldAtoms"] != "0"
        || row["priority"].as_u64().is_none()
        || row["fillsTruncated"] == true
        || !row["cancelBlock"].is_null()
        || !row["cancelTransaction"].is_null()
        || !row["expiresMs"].is_null()
        || !row["deadlineDaa"].is_null()
        || !row["maxFeeSompi"].is_null()
        || (filled > 0 && row["takerOnlyBlock"] != json!(point.accepting))
        || (filled == 0 && !row["takerOnlyBlock"].is_null())
    {
        return None;
    }
    let full = limit(payer, buy, lots, tick).reservation(book.rules()).ok()?;
    let rest = limit(payer, buy, unfilled, tick).reservation(book.rules()).ok()?;
    let gross = row["grossSompi"].as_u64()?;
    let improvement = row["priceImprovementSompi"].as_u64()?;
    let cash = row["releasedSompi"].as_u64()?;
    if (filled == 0) != (gross == 0)
        || row["releasedAtoms"] != rest.atoms.to_string()
        || rest.sompi.checked_add(improvement)? != cash
        || (buy && (order.side.deposit()?.0 != full.sompi || cash.checked_add(gross)? != full.sompi))
        || (!buy && (cash != 0 || improvement != 0))
    {
        return None;
    }
    Some(Amounts {
        reserved_atoms: (!buy).then_some(full.atoms),
        reserved_sompi: buy.then_some(full.sompi),
        held_atoms: (!buy).then_some(0),
        held_sompi: buy.then_some(0),
        filled: Some(u128::from(filled).checked_mul(book.lot_atoms)?),
        improvement: buy.then_some(improvement),
        prevention: Some(Prevention {
            lot_atoms: book.lot_atoms,
            lots,
            tick,
            unfilled,
            returned_atoms: (!buy).then_some(rest.atoms),
            returned_sompi: buy.then_some(rest.sompi),
            buyer_cost: buy.then_some(gross),
        }),
        ..Amounts::default()
    })
}

// A taker receives its complete purchase during placement only if every
// fill was its own action in this accepting block. The indexed reader
// already checked the mirrored rows, distinct sequence keys and totals.
pub(super) fn compact_fills(row: &mut Value, key: Hash64) {
    let Some(object) = row.as_object_mut() else { return };
    let Some(Value::Array(fills)) = object.remove("fills") else { return };
    if let Some(first) = fills.first()
        && object.get("fillsTruncated") != Some(&Value::Bool(true))
        && fills.iter().all(|f| f["taker"] == json!(key) && f["block"] == first["block"])
    {
        object.insert("takerOnlyBlock".into(), first["block"].clone());
    }
}

// Reservation depends only on side, lots, tick and the pinned book rules.
fn limit(owner: Hash64, buy: bool, lots: u64, tick: u32) -> Limit {
    Limit { owner, side: if buy { Direction::Buy } else { Direction::Sell }, lots, tick, expires_ms: 0, max_fee: 0 }
}

fn holding(row: &Value, book: Profile, id: Hash64, model: Hash64, payer: Hash64, period: u64) -> Option<Assets> {
    if row["orderId"] != json!(id)
        || row["model"] != json!(model)
        || row["owner"] != json!(payer)
        || row["lotAtoms"] != book.lot_atoms.to_string()
        || row["fillsTruncated"] == true
        || row["releasedAtoms"] != "0"
    {
        return None;
    }
    let tick = u32::try_from(row["tick"].as_u64()?).ok()?;
    let buy = row["buy"].as_bool()?;
    let lots = row["lots"].as_u64()?;
    let left = row["remainingLots"].as_u64()?;
    let filled = row["filledLots"].as_u64()?;
    let cash = row["releasedSompi"].as_u64()?;
    if left.checked_add(filled)? != lots || row["unfilledLots"] != left {
        return None;
    }
    let full = limit(payer, buy, lots, tick).reservation(book.rules()).ok()?;
    let held = if left == 0 { Assets::default() } else { limit(payer, buy, left, tick).reservation(book.rules()).ok()? };
    if row["heldAtoms"] != held.atoms.to_string() || row["heldSompi"] != held.sompi {
        return None;
    }
    if period == CONTINUOUS {
        let status = if left == 0 {
            "filled"
        } else if filled > 0 {
            "partial"
        } else {
            "resting"
        };
        if book.listing.is_none()
            || row["status"] != status
            || row["priority"].as_u64().is_none()
            || row["priceImprovementSompi"] != cash
            || (!buy && cash != 0)
            || (buy && held.sompi.checked_add(cash)?.checked_add(row["grossSompi"].as_u64()?)? != full.sompi)
        {
            return None;
        }
    } else if row["status"] != "open" || row["period"] != period || filled != 0 || cash != 0 {
        return None;
    }
    Some(held)
}
