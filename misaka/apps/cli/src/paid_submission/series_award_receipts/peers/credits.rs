//! Three identical aggregate observations cannot establish that each
//! recipient's output is known. The SDK checks the signed book separately.
use super::{Value, cut_amount};
use std::collections::BTreeMap;

pub(super) fn complete(cases: &[Value], sources: &[Value], history: &Value) -> Option<()> {
    let summary = &history["serviceCredits"];
    let shown = summary["rows"].as_array()?;
    if shown.len() > 32 || summary["count"] != shown.len().to_string() || cases.len() != sources.len() {
        return None;
    }
    let mut rows = shown.iter();
    let mut totals = [[0u128; 2]; 3];
    let mut outputs = BTreeMap::new();
    let mut drains = BTreeMap::new();
    for (case, src) in cases.iter().zip(sources) {
        let mut split = [0u64; 2];
        let parts = case["partCount"].as_u64()?;
        if parts == 0 || parts > shown.len() as u64 {
            return None;
        }
        let mut posting = |col: usize, part: Option<u64>, block: Option<&str>, to: Option<&str>| -> Option<u64> {
            let row = rows.next()?;
            let n = cut_amount(&row["amountSompi"])?;
            let owner = row["recipient"].as_str()?;
            let at = row["block"].as_str()?;
            if n == 0
                || owner.is_empty()
                || at.is_empty()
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
        if split != [cut_amount(&src["queuedSompi"])?, cut_amount(&src["paidSompi"])?] {
            return None;
        }
    }
    for (i, key) in ["delivery", "adjudication", "refund"].iter().enumerate() {
        if summary[*key]["queuedSompi"] != totals[i][0].to_string() || summary[*key]["paidSompi"] != totals[i][1].to_string() {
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
