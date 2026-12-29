//! RFC-0019 read-only order observations. A consistent RPC projection is
//! neither a proof of ancestry nor authority for an external withdrawal.
use crate::{Hash64, config::params::Params, palw_state_v2::moe3_order::batch::Profile};
use serde_json::{Value, json};

mod checkpoint;
mod contract;
mod rows;
pub use checkpoint::{OrderCheckpoint, check_order_publication, next_order_checkpoint};
pub use contract::OrderContract;
#[cfg(test)]
mod tests;

pub const SETTLEMENT_VIEW: &str = "moe3-order-settlement-v1";
const DISPLAY: usize = 64;
const INVALID: &str = "inconsistent market order settlement";
type Check<T = ()> = Result<T, &'static str>;
pub type Anchor = (Hash64, Hash64);

fn check(ok: bool) -> Check {
    ok.then_some(()).ok_or(INVALID)
}

fn fields(v: &Value, names: &str) -> Check {
    let map = v.as_object().ok_or(INVALID)?;
    check(map.len() == names.split_whitespace().count() && names.split_whitespace().all(|k| map.contains_key(k)))
}

fn id(v: &Value) -> Check<Hash64> {
    let text = v.as_str().ok_or(INVALID)?;
    let h = text.parse::<Hash64>().map_err(|_| INVALID)?;
    check(h != Hash64::default() && h.to_string() == text)?;
    Ok(h)
}

pub fn atoms(value: &str) -> Result<u128, &'static str> {
    if value.is_empty()
        || value.len() > 39
        || (value.len() > 1 && value.starts_with('0'))
        || !value.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("expected canonical unsigned decimal atoms");
    }
    value.parse().map_err(|_| "POSITION atoms exceed u128")
}

fn quantity(v: &Value) -> Check<u128> {
    atoms(v.as_str().ok_or(INVALID)?)
}

fn n(v: &Value) -> Check<u64> {
    quantity(v)?.try_into().map_err(|_| INVALID)
}

pub fn valid_query(tip: Hash64, order: Hash64, previous: Option<Anchor>) -> bool {
    let zero = Hash64::default();
    tip != zero && order != zero && previous.is_none_or(|(b, r)| b != zero && r != zero)
}

#[derive(Clone, Copy)]
struct Book {
    order: Hash64,
    p: Profile,
    burn_only: bool,
    market_one: bool,
}

struct Snapshot {
    anchor: Anchor,
    daa: u64,
    elapsed: u64,
    // Settlement annotations belong to this observation, not to the native
    // order or trade identity. Compare the original fields without them.
    row: Value,
    labels: Vec<String>,
}

impl Snapshot {
    fn parse(v: &Value, book: Book, historical: bool) -> Check<Self> {
        fields(v, "block root daa elapsedMs row")?;
        let anchor = (id(&v["block"])?, id(&v["root"])?);
        let daa = n(&v["daa"])?;
        let elapsed = n(&v["elapsedMs"])?;
        check(daa >= book.p.activation_daa)?;
        let mut row = v["row"].clone();
        let label = row.as_object_mut().ok_or(INVALID)?.remove("settlement").ok_or(INVALID)?;
        check(if historical { label == "historical" } else { label.is_string() })?;
        let mut labels = Vec::new();
        if let Some(entries) = row.get_mut("fills") {
            let array = entries.as_array_mut().ok_or(INVALID)?;
            check(array.len() <= DISPLAY.min(book.p.max_orders as usize))?;
            if !historical {
                for fill in array {
                    let tag = fill.as_object_mut().ok_or(INVALID)?.remove("settlement").ok_or(INVALID)?;
                    labels.push(tag.as_str().ok_or(INVALID)?.into());
                }
            }
        }
        rows::validate(&row, book)?;
        Ok(Self { anchor, daa, elapsed, row, labels })
    }

    fn fills(&self) -> &[Value] {
        self.row["fills"].as_array().map_or(&[], Vec::as_slice)
    }
    fn complete(&self) -> bool {
        self.row["fillsTruncated"] != true
    }
    fn missing(&self) -> bool {
        self.row["status"] == "not-found"
    }
    fn terminal(&self) -> bool {
        matches!(self.row["status"].as_str(), Some("closed" | "cancelled" | "expired" | "self-match-prevented" | "filled"))
    }

    // An order ID is the transaction ID. Reacceptance can change priority,
    // trade legs and cancellation, but cannot change signed order terms.
    // A historical auction cancellation discloses no original quantity.
    fn same_terms(&self, other: &Self) -> Check {
        if self.missing() || other.missing() {
            return Ok(());
        }
        check(self.row.get("fills").is_some() == other.row.get("fills").is_some())?;
        for key in ["model", "owner", "buy", "lots", "lotAtoms", "tick", "period", "deadlineDaa", "expiresMs", "maxFeeSompi"] {
            if !self.row[key].is_null() && !other.row[key].is_null() {
                check(self.row[key] == other.row[key])?;
            }
        }
        if self.row.get("fills").is_none() && self.row["status"] != "cancelled" && other.row["status"] != "cancelled" {
            let period = |row: &Value| -> Check<u64> {
                if row["status"] == "closed" {
                    Ok(crate::palw_state_v2::moe3_order::batch::venue::ROUND_BASE + n(&row["clearing"]["period"])?)
                } else {
                    use crate::palw_state_v2::moe3_order::batch::venue::{internal_period, period_v7};
                    let signed = n(&row["period"])?;
                    internal_period(period_v7(signed), signed).ok_or(INVALID)
                }
            };
            check(period(&self.row)? == period(&other.row)?)?;
            if self.row["buy"] == true {
                let reserve = |row: &Value| -> Check<u64> {
                    if row["status"] == "closed" {
                        n(&row["grossSompi"])?.checked_add(n(&row["releasedSompi"])?).ok_or(INVALID)
                    } else {
                        n(&row["heldSompi"])
                    }
                };
                check(reserve(&self.row)? == reserve(&other.row)?)?;
            }
        }
        Ok(())
    }

    fn extends(&self, old: &Self) -> Check {
        check(self.daa >= old.daa && self.elapsed >= old.elapsed)?;
        if self.anchor.0 == old.anchor.0 {
            return check(self.anchor == old.anchor && self.daa == old.daa && self.elapsed == old.elapsed && self.row == old.row);
        }
        if old.terminal() {
            return check(self.row == old.row);
        }
        if old.missing() {
            return Ok(());
        }
        check(!self.missing())?;
        self.same_terms(old)?;
        if old.row["status"] == "open" {
            check(matches!(self.row["status"].as_str(), Some("open" | "closed" | "cancelled")))?;
            if self.row["status"] != "cancelled" {
                check(self.row["referenceTick"] == old.row["referenceTick"])?;
            }
            return check(self.row["status"] != "open" || self.row["registered"] == old.row["registered"]);
        }
        check(self.row["priority"] == old.row["priority"])?;
        let prior = n(&old.row["filledLots"])?;
        let filled = n(&self.row["filledLots"])?;
        check(filled >= prior)?;
        if filled == prior {
            return check(
                self.complete() == old.complete() && self.fills() == old.fills() && self.row["grossSompi"] == old.row["grossSompi"],
            );
        }
        check(n(&self.row["grossSompi"])? > n(&old.row["grossSompi"])?)?;
        if self.complete() {
            // All taker matches belong to placement. A resting order can
            // acquire further fills only as maker, even at a flat DAA.
            return check(
                old.complete()
                    && self.fills().starts_with(old.fills())
                    && self.fills()[old.fills().len()..].iter().all(|fill| fill["maker"] == self.row["orderId"]),
            );
        }
        // A truncated counterparty index may hide a prior leg. It cannot
        // replace the leg at an already visible execution coordinate or
        // report the same order pair with a different price, block or fee.
        let coordinate = |row: &Value| -> Check<(u64, u64)> { Ok((n(&row["tradeSequence"])?, n(&row["tradeIndex"])?)) };
        let last = old.fills().last().map(coordinate).transpose()?;
        // Truncation is by counterparty before sorting by execution
        // coordinate. Even disjoint displays remain subsets of the new
        // cumulative fill. Count their union once, in native gross units.
        let cash = if self.row["buy"] == true { "costSompi" } else { "sellerGrossSompi" };
        let mut visible = 0u64;
        let mut gross = 0u64;
        for fill in old.fills().iter().chain(self.fills().iter().filter(|f| !old.fills().contains(f))) {
            visible = visible.checked_add(n(&fill["lots"])?).ok_or(INVALID)?;
            gross = gross.checked_add(n(&fill[cash])?).ok_or(INVALID)?;
        }
        check(visible <= filled && gross <= n(&self.row["grossSompi"])?)?;
        for new in self.fills() {
            let key = coordinate(new)?;
            if old.complete() && !old.fills().contains(new) {
                check(new["maker"] == self.row["orderId"] && last.is_none_or(|last| key > last))?;
            }
            for prior in old.fills() {
                if key == coordinate(prior)?
                    || (new["taker"] == prior["taker"] && new["maker"] == prior["maker"])
                    || (new["taker"] == prior["maker"] && new["maker"] == prior["taker"])
                {
                    check(new == prior)?;
                }
            }
        }
        Ok(())
    }
}

fn labels(doc: &Value, latest: &Snapshot, safe: &Snapshot) -> Check {
    latest.extends(safe)?;
    let settled = safe.terminal() && safe.complete();
    let status = if latest.missing() {
        "not-observed"
    } else if settled {
        "settled"
    } else {
        "provisional"
    };
    let protected = if safe.missing() {
        "not-observed"
    } else if settled {
        "settled"
    } else if safe.terminal() {
        "protected-incomplete"
    } else {
        "protected-open"
    };
    check(
        doc["status"] == status
            && doc["latest"]["row"]["settlement"] == status
            && doc["settled"]["row"]["settlement"] == protected
            && safe.labels.iter().all(|label| label == "settled"),
    )?;
    for (fill, label) in latest.fills().iter().zip(&latest.labels) {
        if safe.fills().contains(fill) {
            check(label == "settled")?;
        } else {
            // A hidden protected leg cannot be independently matched.
            check(label == if safe.complete() { "provisional" } else { "unknown" })?;
        }
    }
    Ok(())
}

fn comparison(change: &Value, previous: Option<Anchor>, latest: &Snapshot, safe: &Snapshot, book: Book) -> Check {
    let Some(anchor) = previous else {
        return check(change.is_null());
    };
    let relation = change["relation"].as_str().ok_or(INVALID)?;
    if relation == "previous-unavailable" {
        return check(
            anchor.0 != latest.anchor.0
                && anchor.0 != safe.anchor.0
                && *change == json!({"relation":"previous-unavailable","fillComparisonComplete":false}),
        );
    }
    fields(change, "relation previous rowChanged removedFillIndices fillComparisonComplete removedClearingReceipt currentStatus")?;
    let old = Snapshot::parse(&change["previous"], book, true)?;
    check(old.anchor == anchor && change["currentStatus"] == latest.row["status"])?;
    old.same_terms(latest)?;
    old.same_terms(safe)?;
    let same = anchor.0 == latest.anchor.0;
    check(same == (relation == "same"))?;
    if old.anchor.0 == safe.anchor.0 {
        check(matches!(relation, "same" | "extended"))?;
        old.extends(safe)?;
    }
    let detached = match relation {
        "same" | "extended" => {
            latest.extends(&old)?;
            // Both points are ancestors of latest. DAA and market time
            // can plateau, so check comparability without guessing order.
            check(old.extends(safe).is_ok() || safe.extends(&old).is_ok())?;
            false
        }
        "rolled-back" => {
            old.extends(latest)?;
            true
        }
        "off-branch" => true,
        _ => return Err(INVALID),
    };
    let complete = old.complete() && latest.complete();
    let changed = change["rowChanged"].as_bool().ok_or(INVALID)?;
    check(
        change["fillComparisonComplete"] == complete
            && (changed || old.row == latest.row)
            && (!(complete || same) || changed == (old.row != latest.row)),
    )?;
    // Missing from a truncated display does not establish removal.
    let removed: Vec<_> = if detached && latest.complete() {
        old.fills().iter().enumerate().filter_map(|(i, f)| (!latest.fills().contains(f)).then_some(i)).collect()
    } else {
        Vec::new()
    };
    check(change["removedFillIndices"] == json!(removed))?;
    let receipt = (detached && old.row["clearing"] != latest.row["clearing"]).then(|| &old.row["clearing"]["receipt"]);
    check(change["removedClearingReceipt"] == json!(receipt))
}

fn observation(doc: &Value, tip: Hash64, previous: Option<Anchor>, book: Book) -> Check {
    let anchor = previous.map(|(block, root)| json!({"block":block,"root":root}));
    check(
        valid_query(tip, book.order, previous)
            && doc["kind"] == SETTLEMENT_VIEW
            && doc["version"] == 1
            && doc["tip"] == json!(tip)
            && doc["order"] == json!(book.order)
            && doc.get("previousAnchor") == Some(&json!(anchor))
            && doc["externalWithdrawalAuthorized"] == false,
    )?;
    let keys = "kind version network genesis consensusParamsId consensusScheduleId profileId order tip daa externalWithdrawalAuthorized previousAnchor latest safe settled comparison status";
    if matches!(doc["status"].as_str(), Some("pending" | "safety-stop")) {
        fields(doc, keys)?;
        return check(["latest", "safe", "settled", "comparison"].iter().all(|key| doc[*key].is_null()));
    }
    fields(doc, &format!("{keys} generation"))?;
    n(&doc["generation"])?;
    let latest = Snapshot::parse(&doc["latest"], book, false)?;
    let safe = Snapshot::parse(&doc["settled"], book, false)?;
    check(
        latest.anchor.0 == tip && latest.daa == n(&doc["daa"])? && doc["safe"] == json!({"block":safe.anchor.0,"root":safe.anchor.1}),
    )?;
    labels(doc, &latest, &safe)?;
    comparison(&doc["comparison"], previous, &latest, &safe, book)
}

/// Validate a v1 observation against the locally adopted schedule at every
/// reported coordinate. A pending or unavailable result remains explicit.
pub fn check_order_result(doc: &Value, params: &Params, tip: Hash64, order: Hash64, previous: Option<Anchor>) -> Check {
    native_contract(doc, params)?.check_result(doc, tip, order, previous)
}

fn native_contract(doc: &Value, params: &Params) -> Check<OrderContract> {
    let daa = n(&doc["daa"])?;
    let contract = OrderContract::from_params(params, daa)?;
    for point in [&doc["settled"], &doc["comparison"]["previous"]] {
        if !point.is_null() {
            let at = n(&point["daa"])?;
            check(
                params.palw_tx_profile_at(at) == params.palw_tx_profile_at(daa)
                    && params.palw_market_book_at(at) == Some(contract.book),
            )?;
        }
    }
    Ok(contract)
}
