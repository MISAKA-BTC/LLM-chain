//! Three identical aggregate observations cannot establish that each
//! recipient's output is known. The SDK checks the signed book separately.
use super::{Value, cut_amount};
use std::collections::{BTreeMap, BTreeSet};

// Only compare complete projections from the SDK. A reused slot, output
// or recipient is legal. Reusing a posted liability is not.
fn remember(v: &Value, known: &mut BTreeSet<String>) -> Option<()> {
    let key = v.as_str()?;
    (key.len() == 128
        && key.bytes().all(|b| matches!(b,b'0'..=b'9' | b'a'..=b'f'))
        && key.bytes().any(|b| b != b'0')
        && known.insert(key.to_owned()))
    .then_some(())
}

pub(super) fn complete(cases: &[Value], sources: &[Value], history: &Value) -> Option<()> {
    let summary = &history["serviceCredits"];
    let shown = summary["rows"].as_array()?;
    if shown.len() > 32 || summary["count"] != shown.len().to_string() || cases.len() != sources.len() {
        return None;
    }
    let mut rows = shown.iter();
    let cut = history.get("atMiss").or_else(|| history.get("atLock"));
    let mut totals = [[0u128; 2]; 3];
    let mut outputs = BTreeMap::new();
    let mut drains = BTreeMap::new();
    let mut known = BTreeSet::new();
    let inventory = history.get("inventory")?;
    let current = inventory.get("current")?;
    remember(current, &mut known)?;
    let missed = inventory.get("missed")?;
    let locked = inventory.get("locked")?;
    if missed.is_null() != history.get("atMiss").is_none()
        || locked.is_null() != history.get("atLock").is_none()
        || !locked.is_null() && locked != current
        || !missed.is_null() && !locked.is_null() && history["atMiss"]["block"] == history["atLock"]["block"] && missed != locked
    {
        return None;
    }
    if !missed.is_null() && missed != current {
        remember(missed, &mut known)?;
    }
    let mut deposits = BTreeSet::new();
    for (case, src) in cases.iter().zip(sources) {
        let source = case["source"].as_str()?;
        if source.is_empty() || !deposits.insert(source) || src["source"] != case["source"] {
            return None;
        }
        remember(&case["depositId"], &mut known)?;
        remember(&case["balanceId"], &mut known)?;
        if src["balanceId"] != case["balanceId"] {
            return None;
        }
        if let Some(end) = case.get("outcome").filter(|v| !v.is_null()) {
            remember(&end["releaseId"], &mut known)?;
            for provider in end["providers"].as_array()? {
                if cut_amount(&provider["reservedSompi"])? != 0 {
                    remember(&provider["reserveId"], &mut known)?;
                } else if provider.get("reserveId").is_some() {
                    return None;
                }
            }
        }
        let mut split = [0u64; 2];
        let parts = case["partCount"].as_u64()?;
        if parts == 0 || parts > shown.len() as u64 {
            return None;
        }
        let mut posting = |col: usize, part: Option<u64>, block: Option<&str>, to: Option<&str>| -> Option<u64> {
            let row = rows.next()?;
            remember(&row["creditId"], &mut known)?;
            let n = cut_amount(&row["amountSompi"])?;
            let owner = row["recipient"].as_str()?;
            let at = row["block"].as_str()?;
            if n == 0
                || owner.is_empty()
                || at.is_empty()
                || row["depositId"] != case["depositId"]
                || row["source"] != case["source"]
                || row["purpose"] != ["delivery", "adjudication", "refund"][col]
                || (match part {
                    Some(i) => row["partIndex"].as_u64() != Some(i),
                    None => !row.get("partIndex")?.is_null(),
                })
                || block.is_some_and(|id| id != at)
                || to.is_some_and(|id| id != owner)
            {
                return None;
            }
            let d = row.get("drain")?;
            let side = usize::from(!d.is_null());
            if side == 1 {
                let paid = d["block"].as_str()?;
                let tx = d["transactionId"].as_str()?;
                let index = u32::try_from(d["outputIndex"].as_u64()?).ok()?;
                let value = cut_amount(&d["valueSompi"])?;
                if paid == at
                    || paid.is_empty()
                    || tx.is_empty()
                    || drains.insert((paid, owner), (tx, index)).is_some_and(|old| old != (tx, index))
                {
                    return None;
                }
                let (identity, remaining) = outputs.entry((tx, index)).or_insert(((paid, owner, value), value));
                if *identity != (paid, owner, value) {
                    return None;
                }
                *remaining = remaining.checked_sub(n)?;
            }
            totals[col][side] = totals[col][side].checked_add(n.into())?;
            split[side] = split[side].checked_add(n)?;
            Some(n)
        };
        let at_cut = case.get("failureBalance").and_then(|f| f.get("atCut"));
        let mut early_delivery = 0u64;
        let mut delivery = 0u64;
        for i in 0..parts {
            let at = if i == 0 {
                Some(case["firstBlock"].as_str()?)
            } else if i + 1 == parts {
                Some(case["lastBlock"].as_str()?)
            } else {
                None
            };
            delivery = delivery.checked_add(posting(0, Some(i), at, None)?)?;
            if at_cut.and_then(|v| v["partCount"].as_u64()) == Some(i + 1) {
                early_delivery = delivery;
            }
        }
        if delivery != cut_amount(&case["deliverySompi"])? {
            return None;
        }
        let end = &case["outcome"];
        if !end.is_null() {
            billing(case, end, parts)?;
            for (col, key, owner) in [(1, "adjudicationSompi", &end["adjudicator"]), (2, "refundSompi", &case["refundTo"])] {
                let n = cut_amount(&end[key])?;
                if n > 0 && posting(col, None, Some(end["block"].as_str()?), Some(owner.as_str()?))? != n {
                    return None;
                }
            }
        }
        let current = split[0].checked_add(split[1])?;
        let burn = cut_amount(&case["burnSompi"])?;
        let held = cut_amount(&case["heldSompi"])?;
        let retained = match case.get("outcome")? {
            Value::Null if held > 0 => held,
            release if !release.is_null() && held == 0 => cut_amount(&release["reservedSompi"])?,
            _ => return None,
        };
        if burn == 0 || current.checked_add(burn)?.checked_add(retained)? != cut_amount(&case["depositSompi"])? {
            return None;
        }
        if let Some(cut) = cut {
            let row = cut["visibleSources"].as_array()?.iter().find(|r| r["source"] == case["source"]);
            check_balance(&case["failureBalance"], row, early_delivery, current)?;
            if let Some(cash) = row {
                let first = at_cut?;
                let same = first["partCount"].as_u64()? == parts && (cut_amount(&first["heldSompi"])? == 0) == !end.is_null();
                if first["balanceId"] != cash["balanceId"] || same != (first["balanceId"] == case["balanceId"]) {
                    return None;
                }
                if !same {
                    remember(&first["balanceId"], &mut known)?;
                }
            }
        } else if case.get("failureBalance").is_some() {
            return None;
        }
        if split != [cut_amount(&src["queuedSompi"])?, cut_amount(&src["paidSompi"])?] {
            return None;
        }
    }
    for (i, key) in ["delivery", "adjudication", "refund"].iter().enumerate() {
        if summary[*key]["queuedSompi"] != totals[i][0].to_string() || summary[*key]["paidSompi"] != totals[i][1].to_string() {
            return None;
        }
    }
    for (i, key) in ["queuedSompi", "paidSompi"].into_iter().enumerate() {
        if history[key] != totals.iter().try_fold(0u128, |sum, pair| sum.checked_add(pair[i]))?.to_string() {
            return None;
        }
    }
    (rows.next().is_none()).then_some(())
}

// The SDK verifies the quote against the signed transcript. Require a full
// fee breakdown from all three peers before confirming the comparison.
fn billing(case: &Value, end: &Value, parts: u64) -> Option<()> {
    let b = &end["billing"];
    let f = cut_amount(&b["minimumSompi"])?;
    let used = cut_amount(&b["storedBytes"])?;
    let bytes = cut_amount(&b["storageBytes"])?;
    let units = cut_amount(&b["verificationUnits"])?;
    let measured = cut_amount(&end["measuredUnits"])?;
    let unused = cut_amount(&b["unusedDeliverySompi"])?;
    let judge = cut_amount(&b["unusedAdjudicationSompi"])?;
    let storage = cut_amount(&b["unusedStorageSompi"])?;
    let gross = cut_amount(&end["reservedSompi"])?;
    let extra = cut_amount(&b["extraUnits"])?;
    let providers = end["providers"].as_array()?;
    let total = case["totalParts"].as_u64()?;
    let pending = total.checked_sub(parts)?;
    let price = |n: u64| f.checked_mul(n.div_ceil(1024));
    if f == 0
        || used == 0
        || used > bytes
        || units == 0
        || measured > units
        || pending != 0 && measured != 0
        || (pending == 0) != (unused == 0)
        || f.checked_mul(total)? != cut_amount(&case["burnSompi"])?
        || f.checked_mul(parts)? > cut_amount(&case["deliverySompi"])?
        || f.checked_mul(pending)? > unused
        || price(measured)? != cut_amount(&end["adjudicationSompi"])?
        || price(units)? != judge.checked_add(price(measured)?)?
        || price(used)? != gross
        || price(bytes)? != gross.checked_add(storage)?
        || unused.checked_add(judge)?.checked_add(storage)? != cut_amount(&end["refundSompi"])?
        || extra >= providers.len() as u64
        || providers.len() > 32
        || cut_amount(&end["providerCount"])? != providers.len() as u64
    {
        return None;
    }
    let mut previous = "";
    let mut remaining = bytes;
    let mut reserve = gross;
    for (i, p) in providers.iter().enumerate() {
        let id = p["actor"].as_str()?;
        let n = cut_amount(&p["reservedBytes"])?;
        remaining = remaining.checked_sub(n)?;
        let floor = (u128::from(gross) * u128::from(n) / u128::from(bytes)) as u64;
        let amount = floor.checked_add(u64::from((i as u64) < extra))?;
        if id <= previous || n == 0 || cut_amount(&p["reservedSompi"])? != amount {
            return None;
        }
        previous = id;
        reserve = reserve.checked_sub(amount)?;
    }
    (remaining == 0 && reserve == 0).then_some(())
}

// The selected fee prefix is available even when the physical history is
// not. A complete peer observation requires agreement with both.
fn check_balance(balance: &Value, row: Option<&Value>, delivery: u64, current: u64) -> Option<()> {
    let first = balance.get("atCut")?;
    let later = cut_amount(&balance["subsequentCreditsSompi"])?;
    match row {
        None => (first.is_null() && later == current && delivery == 0).then_some(()),
        Some(cash) => {
            let due = cut_amount(&first["creditsSompi"])?;
            let held = cut_amount(&first["heldSompi"])?;
            let reserved = cut_amount(&first["reservedSompi"])?;
            (delivery != 0
                && delivery <= due
                && (held == 0 || delivery == due)
                && first["partCount"].as_u64()? == cash["partCount"].as_u64()?
                && held == cut_amount(&cash["heldSompi"])?
                && reserved == cut_amount(&cash["reservedSompi"])?
                && due == cut_amount(&cash["paidSompi"])?.checked_add(cut_amount(&cash["queuedSompi"])?)?
                && due.checked_add(later)? == current)
                .then_some(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn a_later_credit_cannot_cover_a_short_delivery_prefix_or_an_unobserved_deposit() {
        let mut balance = json!({"atCut":{"partCount":2,"creditsSompi":"11","heldSompi":"7","reservedSompi":"0"},
            "subsequentCreditsSompi":"3"});
        let earlier = json!({"partCount":2,"paidSompi":"5","queuedSompi":"6","heldSompi":"7","reservedSompi":"0"});
        check_balance(&balance, Some(&earlier), 11, 14).unwrap();
        assert!(check_balance(&balance, Some(&earlier), 10, 14).is_none());
        assert!(check_balance(&balance, None, 0, 14).is_none());
        balance["atCut"] = Value::Null;
        assert!(check_balance(&balance, None, 0, 14).is_none());
        balance["subsequentCreditsSompi"] = json!("14");
        check_balance(&balance, None, 0, 14).unwrap();
        assert!(check_balance(&balance, Some(&earlier), 0, 14).is_none());
    }
}

// Snapshot rows can outlive the small physical income receipts. Only a
// separately pinned journal can resolve the previously unknown portion.
pub(super) fn reporter(recoveries: &Value) -> Option<()> {
    let totals = &recoveries["totals"];
    let history = &recoveries["reporterHistory"];
    let read = |v: &Value| {
        let s = v.as_str()?;
        s.parse::<u128>().ok().filter(|n| n.to_string() == s)
    };
    let awarded = read(&totals["awarded"])?;
    if awarded == 0 {
        return history.is_null().then_some(());
    }
    let mut seen = BTreeSet::new();
    remember(&history["basis"], &mut seen)?;
    let count = cut_amount(&history["tranches"])?;
    if count == 0 {
        if history["basis"] != history["history"] {
            return None;
        }
    } else {
        remember(&history["history"], &mut seen)?;
    }
    let paid = read(&history["paidSompi"])?;
    let queued = read(&history["queuedSompi"])?;
    let n = read(&history["redeemedSompi"])?;
    let known = read(&totals["paid"])?.checked_add(read(&totals["queued"])?)?;
    (history.get("virtualGeneration").is_none()
        && history.get("importEpoch").is_none()
        && read(&history["fundedSompi"])? == awarded
        && n.checked_add(read(&totals["unqueued"])?)? == awarded
        && paid.checked_add(queued)? == n
        && paid >= read(&totals["paid"])?
        && queued >= read(&totals["queued"])?
        && known.checked_add(read(&totals["unconfirmed"])?)? == n
        && (u128::from(count)..=u128::from(count) * u128::from(u64::MAX)).contains(&n)
        && (count != 1 || paid == 0 || queued == 0))
        .then_some(())
}
