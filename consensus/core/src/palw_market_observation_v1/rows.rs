use super::*;
use crate::{
    palw_model_market_v1::moe3::{auction::listing::ROUNDS, trade::Creator},
    palw_state_v2::moe3_order::batch::venue::{Policy, ROUND_BASE, internal_period},
};
use std::collections::BTreeSet;

fn price_band(v: &Value, b: Book) -> Check<Policy> {
    let policy = b.p.listing.ok_or(INVALID)?;
    if !b.market_one {
        return Ok(policy);
    }
    check(b.burn_only)?;
    let k = u32::try_from(n(&v["referenceTick"])?).map_err(|_| INVALID)?;
    policy.with_reference(b.p.rules(), k).map_err(|_| INVALID)
}

pub(super) fn validate(v: &Value, b: Book) -> Check {
    if v["status"] == "not-found" {
        return fields(v, "status");
    }
    check(id(&v["orderId"])? == b.order)?;
    let status = v["status"].as_str().ok_or(INVALID)?;
    if status == "cancelled" && v.get("fills").is_none() {
        // Historical auction cancellations retained no quantity or refund.
        fields(
            v,
            "status block cancelBlock cancelTransaction orderId remainingLots heldSompi heldAtoms feeSompi releasedSompi releasedAtoms unfilledLots expiresMs deadlineDaa",
        )?;
        id(&v["cancelTransaction"])?;
        return check(
            id(&v["block"])? == id(&v["cancelBlock"])?
                && ["remainingLots", "heldSompi", "heldAtoms", "feeSompi"].iter().all(|&k| v[k] == "0")
                && ["releasedSompi", "releasedAtoms", "unfilledLots", "expiresMs", "deadlineDaa"].iter().all(|&k| v[k].is_null()),
        );
    }
    id(&v["model"])?;
    id(&v["owner"])?;
    let buy = v["buy"].as_bool().ok_or(INVALID)?;
    let lots = n(&v["lots"])?;
    let filled = n(&v["filledLots"])?;
    let left = lots.checked_sub(filled).ok_or(INVALID)?;
    let open = matches!(status, "open" | "resting" | "partial");
    let held = if open { left } else { 0 };
    check(
        (1..=b.p.max_lots).contains(&lots)
            && quantity(&v["lotAtoms"])? == b.p.lot_atoms
            && n(&v["remainingLots"])? == held
            && n(&v["unfilledLots"])? == left
            && quantity(&v["heldAtoms"])? == if buy { 0 } else { u128::from(held) * b.p.lot_atoms }
            && quantity(&v["releasedAtoms"])? == if buy { 0 } else { u128::from(left - held) * b.p.lot_atoms },
    )?;
    let cash = n(&v["releasedSompi"])?;
    if open {
        n(&v["expiresMs"])?;
        n(&v["deadlineDaa"])?;
        n(&v["maxFeeSompi"])?;
    } else {
        check(v["expiresMs"].is_null() && v["deadlineDaa"].is_null())?;
    }
    let auction = status == "closed";
    let tick = if auction { 0 } else { n(&v["tick"])? };
    check(
        (auction || (1..=u64::from(b.p.max_tick)).contains(&tick))
            && n(&v["heldSompi"])? == if buy { held * tick * 100 } else { 0 }
            && (buy || cash == 0),
    )?;
    if status == "open" {
        let names = "ownerReservedSompi ownerReservedModelAtoms status model owner period buy tick lots maxFeeSompi expiresMs deadlineDaa registered orderId lotAtoms filledLots remainingLots unfilledLots heldSompi heldAtoms releasedSompi releasedAtoms feeSompi";
        fields(v, &format!("{names} {}", if b.market_one { "referenceTick" } else { "" }))?;
        let policy = price_band(v, b)?;
        let period = internal_period(b.market_one, n(&v["period"])?).ok_or(INVALID)?;
        return check(
            (ROUND_BASE..ROUND_BASE + u64::from(ROUNDS)).contains(&period)
                && (u64::from(policy.low)..=u64::from(policy.high)).contains(&tick)
                && v["registered"].is_boolean()
                && filled == 0
                && cash == 0
                && n(&v["feeSompi"])? == 0
                && quantity(&v["ownerReservedSompi"])? >= quantity(&v["heldSompi"])?
                && quantity(&v["ownerReservedModelAtoms"])? >= quantity(&v["heldAtoms"])?,
        );
    }
    let gross = n(&v["grossSompi"])?;
    if auction {
        let base = "status owner buy lots filledLots model orderId remainingLots unfilledLots heldSompi heldAtoms lotAtoms expiresMs deadlineDaa priceSompi grossSompi feeScope feeSompi burnSompi creatorSompi sellerNetSompi releasedSompi releasedAtoms clearing";
        fields(
            v,
            &format!("{base} {} {}", if buy { "priceImprovementSompi" } else { "" }, if b.market_one { "referenceTick" } else { "" }),
        )?;
    } else {
        let base = "orderId model owner buy status tick lots filledLots lotAtoms remainingLots unfilledLots heldSompi heldAtoms releasedSompi releasedAtoms priceImprovementSompi grossSompi burnSompi creatorSompi feeSompi sellerNetSompi priority expiresMs deadlineDaa maxFeeSompi cancelBlock cancelTransaction fills";
        fields(v, &format!("{base} {}", if v["fillsTruncated"] == true { "fillsTruncated" } else { "" }))?;
        check(match status {
            "resting" => filled == 0,
            "partial" => filled > 0 && left > 0,
            "filled" => left == 0,
            "cancelled" | "expired" | "self-match-prevented" => left > 0,
            _ => false,
        })?;
        if status == "cancelled" {
            id(&v["cancelBlock"])?;
            id(&v["cancelTransaction"])?;
        } else {
            check(v["cancelBlock"].is_null() && v["cancelTransaction"].is_null())?;
        }
        if !open {
            check(v["maxFeeSompi"].is_null())?;
        }
        if buy {
            check(
                gross.checked_add(cash) == Some((lots - held) * tick * 100)
                    && gross.checked_add(n(&v["priceImprovementSompi"])?) == Some(filled * tick * 100),
            )?;
        } else {
            check(n(&v["priceImprovementSompi"])? == 0)?;
        }
    }
    // Old books retain their original fee split. Without a model-origin
    // witness only reject an inconsistent split, never select a new rate.
    for rate in [Creator::Genesis, Creator::LegacyRegistered] {
        if b.burn_only && rate == Creator::LegacyRegistered {
            continue;
        }
        let result =
            if auction { clearing(v, b, rate, buy, lots, filled, gross) } else { trades(v, b, rate, buy, tick, filled, gross) };
        if let Ok(exact) = result {
            let fee = rate.fees(gross);
            if ["feeSompi", "burnSompi", "creatorSompi", "sellerNetSompi"]
                .into_iter()
                .zip([Some(gross - fee.net), Some(fee.burn), Some(fee.registrant), (!buy).then_some(fee.net)])
                .all(|(key, amount)| v[key] == json!(amount.filter(|_| exact).map(|x| x.to_string())))
            {
                return Ok(());
            }
        }
    }
    Err(INVALID)
}

fn clearing(v: &Value, b: Book, rate: Creator, buy: bool, lots: u64, filled: u64, gross: u64) -> Check<bool> {
    let c = &v["clearing"];
    fields(c, "receipt block model period priceSompi crossedLots poolLots burnSompi creatorSompi inputRoot fillsRoot")?;
    let block = id(&c["block"])?;
    let model = id(&c["model"])?;
    let root = id(&c["inputRoot"])?;
    id(&c["fillsRoot"])?;
    let period = n(&c["period"])?;
    let policy = price_band(v, b)?;
    let band = u64::from(policy.low)..=u64::from(policy.high);
    let receipt = kaspa_hashes::blake2b_512_keyed(
        b"MISAKA/auction/receipt/v1",
        &[block.as_byte_slice().as_slice(), model.as_byte_slice(), &period.to_be_bytes(), root.as_byte_slice()].concat(),
    );
    let price = n(&c["priceSompi"])?;
    let unit = rate.fees(100).net;
    let tick = price / unit;
    let volume = n(&c["crossedLots"])?.checked_add(n(&c["poolLots"])?).ok_or(INVALID)?;
    n(&c["burnSompi"])?;
    n(&c["creatorSompi"])?;
    check(
        period < u64::from(ROUNDS)
            && id(&c["receipt"])? == receipt
            && c["model"] == v["model"]
            && price % unit == 0
            && (!b.market_one || price == 0 || band.contains(&tick))
            && tick <= u64::from(b.p.max_tick)
            && (if filled == 0 { v["priceSompi"].is_null() } else { price != 0 && v["priceSompi"] == c["priceSompi"] })
            && gross == filled * (if buy { tick * 100 } else { price })
            && v["feeScope"] == if buy { "order" } else { "owner-round" },
    )?;
    if buy {
        let reserve = gross.checked_add(n(&v["releasedSompi"])?).ok_or(INVALID)?;
        let scale = lots * 100;
        let limit = reserve / scale;
        check(
            reserve % scale == 0
                && (1..=u64::from(b.p.max_tick)).contains(&limit)
                && (filled == 0 || limit >= tick)
                && (!b.market_one || band.contains(&limit))
                && gross.checked_add(n(&v["priceImprovementSompi"])?) == Some(filled * limit * 100),
        )?;
    }
    Ok(buy || volume == filled || (gross % 20 == 0 && (rate != Creator::LegacyRegistered || gross % 100 == 0)))
}

fn trades(v: &Value, b: Book, rate: Creator, buy: bool, tick: u64, filled: u64, gross: u64) -> Check<bool> {
    let fills = v["fills"].as_array().ok_or(INVALID)?;
    let truncated = v["fillsTruncated"] == true;
    let priority = n(&v["priority"])?;
    check(priority > 0 && (!truncated || fills.len() == DISPLAY.min(b.p.max_orders as usize)))?;
    let mut peers = BTreeSet::new();
    let mut last = None;
    let mut incoming = None;
    let mut totals = [0u64; 4];
    for f in fills {
        fields(
            f,
            "block taker maker tick lots costSompi sellerNetSompi burnSompi creatorSompi tradeSequence tradeIndex priceSompi buyerCostPerLotSompi sellerGrossSompi buyerBurnSompi buyerCreatorSompi sellerBurnSompi sellerCreatorSompi",
        )?;
        let block = id(&f["block"])?;
        let taker = id(&f["taker"])?;
        let maker = id(&f["maker"])?;
        let seq = n(&f["tradeSequence"])?;
        let index = n(&f["tradeIndex"])?;
        let price = n(&f["tick"])?;
        let lots = n(&f["lots"])?;
        let paid = n(&f["costSompi"])?;
        check((taker == b.order) ^ (maker == b.order))?;
        check(
            peers.insert(if maker == b.order { taker } else { maker })
                && last.is_none_or(|key| key < (seq, index))
                && index < u64::from(b.p.listing.ok_or(INVALID)?.max_matches)
                && (1..=u64::from(b.p.max_tick)).contains(&price)
                && (1..=filled).contains(&lots)
                && paid == price * 100 * lots
                && n(&f["buyerCostPerLotSompi"])? == price * 100
                && n(&f["priceSompi"])? == price * rate.fees(100).net,
        )?;
        last = Some((seq, index));
        if maker == b.order {
            check(seq > priority && price == tick)?;
        } else {
            check(seq == priority && if buy { price <= tick } else { price >= tick })?;
            if let Some((prev, at, prior)) = incoming {
                check(at == block && (truncated || prev + 1 == index) && if buy { prior <= price } else { prior >= price })?;
            } else {
                check(truncated || index == 0)?;
            }
            incoming = Some((index, block, price));
        }
        let buyer = rate.fees(paid);
        let burn = n(&f["sellerBurnSompi"])?;
        let leg = n(&f["sellerCreatorSompi"])?;
        let net = n(&f["sellerNetSompi"])?;
        check(
            n(&f["buyerBurnSompi"])? == buyer.burn
                && n(&f["buyerCreatorSompi"])? == buyer.registrant
                && n(&f["sellerGrossSompi"])? == buyer.net
                && (buyer.net / 20..=buyer.net.div_ceil(20)).contains(&burn)
                && (if rate == Creator::LegacyRegistered {
                    (buyer.net / 100..=buyer.net.div_ceil(100)).contains(&leg)
                } else {
                    leg == 0
                })
                && n(&f["burnSompi"])? == buyer.burn + burn
                && n(&f["creatorSompi"])? == buyer.registrant + leg
                && net.checked_add(burn).and_then(|n| n.checked_add(leg)) == Some(buyer.net),
        )?;
        for (sum, increment) in totals.iter_mut().zip([lots, if buy { paid } else { buyer.net }, burn, leg]) {
            *sum = sum.checked_add(increment).ok_or(INVALID)?;
        }
    }
    let fees = rate.fees(gross);
    check(if truncated {
        totals[0] < filled && totals[1] < gross
    } else {
        totals[0] == filled && totals[1] == gross && (buy || (totals[2], totals[3]) == (fees.burn, fees.registrant))
    })?;
    Ok(true)
}
