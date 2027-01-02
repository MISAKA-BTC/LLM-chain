//! RFC-0016 §11.8. Read the original incoming move, even when its residual
//! was hit or cancelled again in this very block. The selected journal is
//! ordered by continuous::execute, unlike the counterparty-keyed trade index.
use super::super::settlement::{Details, Item};
use super::*;

fn decode_row<T: borsh::BorshDeserialize>(bytes: Option<&[u8]>) -> ResultV<T> {
    borsh::from_slice(bytes.ok_or_else(bad)?).map_err(|_| bad())
}

// Retain the first write for this key and follow all replacements up to
// the child. A later maker update cannot stand in for a missing creation.
fn creation(child: &PalwChainStateV2, delta: &PalwStateDeltaV2, taker: Hash64) -> ResultV<(usize, History)> {
    let target = index(HISTORY, taker);
    let mut first = None;
    let mut previous = None;
    for (i, entry) in delta.entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if key != &target {
            continue;
        }
        if previous != old.as_deref() || new.is_none() {
            return Err(bad());
        }
        replay::check(child, delta.point, key, old.as_deref(), new.as_deref())?;
        if first.is_none() {
            first = Some((i, decode_row(new.as_deref())?));
        }
        previous = new.as_deref();
    }
    if db(child)?.aux.get(&(TABLE, target)).map(Vec::as_slice) != previous {
        return Err(bad());
    }
    first.ok_or_else(bad)
}

struct Move {
    from: usize,
    until: usize,
    fills: Vec<TradeRow>,
}

// A continuous move writes the new history, payout legs, zero or more
// *paired* trades, a receipt iff it traded, and finally advances RUN.
// A zero-fill self-cancel still has its own ordinal and release.
fn movement(
    child: &PalwChainStateV2,
    p: Profile,
    delta: &PalwStateDeltaV2,
    taker: Hash64,
    at: usize,
    h: History,
    rate: Creator,
) -> ResultV<Move> {
    let r = db(child)?;
    let (model, _, _, _) = h.0;
    let cap = p.listing.ok_or_else(bad)?.max_matches as usize;
    let from = at + 1;
    let mut until = None;
    let mut mirror = None;
    let mut fills = Vec::new();
    let mut closed = false;
    let (mut burn, mut leg) = (0u64, 0u64);
    for (i, entry) in delta.entries.iter().enumerate().skip(from) {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if key.starts_with(RUN) {
            let (_, seq): State = decode_row(new.as_deref())?;
            if key != &index(RUN, model) || old.is_none() || seq != h.2.2 || mirror.is_some() || closed == fills.is_empty() {
                return Err(bad());
            }
            replay::check(child, delta.point, key, old.as_deref(), new.as_deref())?;
            return Ok(Move { from, until: until.unwrap_or(i), fills });
        }
        if key.starts_with(HISTORY) {
            return Err(bad());
        }
        if !key.starts_with(TRADE) && !key.starts_with(CLOSE) {
            continue;
        }
        until.get_or_insert(i);
        if closed || old.is_some() || r.aux.get(&(TABLE, key.clone())) != new.as_ref() {
            return Err(bad());
        }
        if key.starts_with(TRADE) {
            replay::check(child, delta.point, key, None, new.as_deref())?;
            if let Some(expected) = mirror.take() {
                if key != &expected {
                    return Err(bad());
                }
                continue;
            }
            let (block, incoming, rank, ordinal, fill): (Hash64, Hash64, u64, u32, TradeRow) = decode_row(new.as_deref())?;
            if block != delta.point.block
                || incoming != taker
                || rank != h.2.2
                || ordinal as usize != fills.len()
                || fills.len() >= cap
                || key != &[TRADE, taker.as_byte_slice(), fill.maker.as_byte_slice()].concat()
            {
                return Err(bad());
            }
            mirror = Some([TRADE, fill.maker.as_byte_slice(), taker.as_byte_slice()].concat());
            burn = burn.checked_add(fill.burn).ok_or_else(bad)?;
            leg = leg.checked_add(fill.creator).ok_or_else(bad)?;
            fills.push(fill);
        } else {
            let row: Receipt = decode_row(new.as_deref())?;
            let root = row.0.3;
            let price = u64::from(fills.first().ok_or_else(bad)?.tick) * rate.fees(100).net;
            if mirror.is_some()
                || key != &index(CLOSE, receipt_id(delta.point.block, model, CONTINUOUS, root))
                || row.0 != (delta.point.block, model, CONTINUOUS, root)
                || row.1 != (price, h.1.1, 0, burn, leg)
                || row.2 != continuous::trade_root(&fills)?
            {
                return Err(bad());
            }
            closed = true;
        }
    }
    Err(bad())
}

// Recreate the same cumulative fee increments as Resting::apply. Rounding
// per fill or per owner would move one order's fee carry to another order.
fn apply_fill(h: &mut History, f: TradeRow, rate: Creator) -> ResultV<(u64, u64)> {
    let before = rate.fees(h.1.2);
    if (before.burn, before.registrant) != (h.2.0, h.2.1) || h.2.3 != 0 {
        return Err(bad());
    }
    let basis = if h.0.2 { f.paid } else { rate.fees(f.paid).net };
    h.1.1 = h.1.1.checked_add(f.lots).filter(|&n| n <= h.1.0).ok_or_else(bad)?;
    h.1.2 = h.1.2.checked_add(basis).ok_or_else(bad)?;
    let after = rate.fees(h.1.2);
    h.2.0 = after.burn;
    h.2.1 = after.registrant;
    h.2.3 = u8::from(h.1.1 == h.1.0);
    Ok((after.burn - before.burn, after.registrant - before.registrant))
}

pub(in crate::palw_state_v2::moe3_order::batch) fn trade(
    child: &PalwChainStateV2,
    profile: Profile,
    delta: &PalwStateDeltaV2,
    order: Hash64,
    taker: Hash64,
    improvement: bool,
) -> ResultV<Details> {
    let r = db(child)?;
    let (at, h) = creation(child, delta, taker)?;
    let (model, payer, buy, tick) = h.0;
    let selected = read::<History>(r, HISTORY, taker)?.ok_or_else(bad)?;
    let rate = audit::history_terms(r, profile, taker, selected)?;
    let owner = if improvement {
        if !buy || taker != order {
            return Err(bad());
        }
        payer
    } else {
        let ask = read::<History>(r, HISTORY, order)?.ok_or_else(bad)?;
        if ask.0.0 != model || ask.0.2 {
            return Err(bad());
        }
        ask.0.1
    };
    let Move { from, until, fills } = movement(child, profile, delta, taker, at, h, rate)?;
    // Maker updates precede the incoming creation in the same order as
    // the trade pairs. Do not search the full history of a resting order.
    let makers: Vec<_> = delta.entries[..at]
        .iter()
        .rev()
        .take_while(|entry| !matches!(entry, PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, .. } if key.starts_with(RUN)))
        .filter_map(|entry| match entry {
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } if key.starts_with(HISTORY) => {
                Some((key, old.as_deref(), new.as_deref()))
            }
            _ => None,
        })
        .take(fills.len())
        .collect();
    if makers.len() != fills.len() {
        return Err(bad());
    }
    let mut details = Details { model, owner, event: taker, amount: 0, items: vec![], from, until };
    let unit = u64::from(tick) * 100;
    let mut incoming: History = (h.0, (h.1.0, 0, 0, 0, 0), (0, 0, h.2.2, 0));
    let mut previous = None;
    for (f, (key, old, new)) in fills.into_iter().zip(makers.into_iter().rev()) {
        let mut maker: History = decode_row(old)?;
        let priority = (if buy { f.tick } else { u32::MAX - f.tick }, maker.2.2);
        let last = read::<History>(r, HISTORY, f.maker)?.ok_or_else(bad)?;
        audit::history_terms(r, profile, f.maker, last)?;
        let (mb, mc) = apply_fill(&mut maker, f, rate)?;
        let (tb, tc) = apply_fill(&mut incoming, f, rate)?;
        if key != &index(HISTORY, f.maker)
            || maker != decode_row::<History>(new)?
            || maker.0 != last.0
            || maker.1.0 != last.1.0
            || maker.2.2 != last.2.2
            || maker.1.1 > last.1.1
            || (maker.2.3 != 1 && incoming.2.3 != 1)
            || previous.is_some_and(|rank| rank >= priority)
            || mb.checked_add(tb) != Some(f.burn)
            || mc.checked_add(tc) != Some(f.creator)
        {
            return Err(bad());
        }
        previous = Some(priority);
        if buy {
            let cash = f.lots.checked_mul(unit).and_then(|n| n.checked_sub(f.paid)).ok_or_else(bad)?;
            incoming.1.3 = incoming.1.3.checked_add(cash).ok_or_else(bad)?;
            if improvement && cash > 0 {
                details.items.push(Item { order: f.maker, lots: f.lots, gross: cash });
            }
        }
        if !improvement && f.seller == owner {
            details.amount = details.amount.checked_add(f.proceeds).ok_or_else(bad)?;
            let gross = rate.fees(f.paid).net;
            if buy {
                details.items.push(Item { order: f.maker, lots: f.lots, gross });
            }
        }
    }
    if h.2.3 == 4 {
        let lots = incoming.1.0.checked_sub(incoming.1.1).filter(|&n| n > 0).ok_or_else(bad)?;
        incoming.2.3 = 4;
        if buy {
            let cash = lots.checked_mul(unit).ok_or_else(bad)?;
            incoming.1.3 = incoming.1.3.checked_add(cash).ok_or_else(bad)?;
            if improvement {
                details.items.push(Item { order: taker, lots, gross: cash });
            }
        } else {
            incoming.1.4 = u128::from(lots).checked_mul(profile.lot_atoms).ok_or_else(bad)?;
        }
    }
    if improvement {
        details.amount = incoming.1.3;
    } else if !buy && order == taker {
        details.items.push(Item { order: taker, lots: incoming.1.1, gross: incoming.1.2 });
    }
    if incoming != h || details.amount == 0 || (!improvement && !details.items.iter().any(|item| item.order == order)) {
        return Err(bad());
    }
    Ok(details)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_model_market_v1::moe3::{MarketAmounts, auction::listing::SWITCH_MS};

    fn fixture(actions: &[(u64, bool, u32, u64)]) -> (PalwChainStateV2, Profile, PalwStateDeltaV2) {
        let h = Hash64::from_u64_word;
        let p = Profile {
            activation_daa: 10,
            max_step_ms: SWITCH_MS,
            lot_atoms: 1,
            max_tick: 150,
            max_orders: 8,
            max_lots: 50,
            listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
            mdc: None,
        };
        let model = h(10);
        let mut parent = super::super::tests::metering_tip(model, p, SWITCH_MS, h(20));
        parent.classes.insert(
            model,
            PalwClassStateV2 {
                artifact_root: model,
                slash_value_per_pwu: 1,
                pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
                status: PalwClassStatusV2::Active,
                registered_daa: 0,
                registrant_bond: None,
                fused_attention: false,
            },
        );
        let r = parent.kernel_route.as_mut().unwrap();
        let market =
            MarketAmounts { virtual_cash: 950000, real_cash: 0, seed_floor: 0, inventory: 100, holders: 100, issued: 200, retired: 0 };
        r.aux.insert((TABLE, key(b'z', model.as_byte_slice())), borsh::to_vec(&model).unwrap());
        r.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&market).unwrap());
        for owner in [h(20), h(21)] {
            r.aux.insert((TABLE, wallet_position(model, owner)), borsh::to_vec(&50u128).unwrap());
        }
        let point = PalwBlockContextV2 { block: h(8), daa_score: 21, blue_score: 21, subsidy: 0 };
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1 { batch_auction: Some(p), current_protocol_cut: Some(1), ..Default::default() };
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        for (i, &(payer, buy, tick, lots)) in actions.iter().enumerate() {
            let owner = h(payer);
            let nonce = b.state.moe3_next_nonce(model, owner).unwrap();
            let side = Side::Limit { period: CONTINUOUS, buy, tick, lots, nonce, max_fee: 10000, expires_ms: SWITCH_MS + 1000 };
            let order = Order { genesis: h(1), model, bond: None, deadline: 30, side };
            accept_order(&mut b, &point, order, owner, h(30 + i as u64)).unwrap();
        }
        let old = PalwBlockContextV2 { block: h(7), daa_score: 20, blue_score: 20, subsidy: 0 };
        b.entries.push(PalwDeltaEntryV2::LastPoint { old: Some(old), new: Some(point) });
        b.state.last_point = Some(point);
        let delta = PalwStateDeltaV2 { point, entries: std::mem::take(&mut b.entries) };
        (b.state.clone(), p, delta)
    }

    #[test]
    fn auction_and_continuous_clocks_keep_the_original_market_block() {
        let h = Hash64::from_u64_word;
        let (_, p, _) = fixture(&[]);
        for elapsed in [0, SWITCH_MS] {
            let selected = super::super::tests::metering_tip(h(10), p, elapsed, h(20));
            let r = db(&selected).unwrap();
            assert!(matches_opening(r, h(10), h(3)));
            assert!(!matches_opening(r, h(10), h(4)));
            assert!(matches_opening(r, h(11), h(4)));
        }
    }

    #[test]
    fn seller_fee_carry_survives_reopen_and_cannot_be_rebased_before_undo() {
        let h = Hash64::from_u64_word;
        let fill = TradeRow { maker: h(1), buyer: h(2), seller: h(3), tick: 1, lots: 1, paid: 100, proceeds: 90, burn: 10, creator: 0 };
        for (rate, gross, extra, burn) in [(Creator::Genesis, 190, 0, 9), (Creator::LegacyRegistered, 188, 1, 9), (Creator::Developer, 190, 1, 8)] {
            let mut row: History = ((h(4), h(3), false, 1), (2, 0, 0, 0, 0), (0, 0, 1, 0));
            assert_eq!(apply_fill(&mut row, fill, rate).unwrap(), (4, 0));
            let persisted = borsh::to_vec(&row).unwrap();
            let mut restored: History = borsh::from_slice(&persisted).unwrap();
            assert_eq!(apply_fill(&mut restored, fill, rate).unwrap(), (burn - 4, extra));
            assert_eq!((restored.1.2, restored.2.0, restored.2.1), (gross, burn, extra));
            assert!(apply_fill(&mut restored, fill, rate).is_err());
            row.2.0 = 0;
            assert!(apply_fill(&mut row, fill, rate).is_err());
        }
    }

    #[test]
    fn valid_final_fill_does_not_excuse_a_wrong_intermediate_seller_fee() {
        let h = Hash64::from_u64_word;
        let (child, _, delta) = fixture(&[(20, false, 101, 3), (21, true, 101, 1), (21, true, 101, 1)]);
        let target = index(HISTORY, h(30));
        let mut updates = 0;
        for entry in &delta.entries {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: Some(old), new: Some(new) } = entry else { continue };
            if key != &target { continue; }
            replay::check(&child, delta.point, key, Some(old), Some(new)).unwrap();
            let mut previous: History = borsh::from_slice(old).unwrap();
            previous.2.0 += 1;
            let forged = borsh::to_vec(&previous).unwrap();
            assert!(replay::check(&child, delta.point, key, Some(&forged), Some(new)).is_err());
            updates += 1;
        }
        assert_eq!(updates, 2);
    }

    #[test]
    fn same_owner_orders_keep_separate_rounding_and_exclude_later_moves() {
        let h = Hash64::from_u64_word;
        let (child, p, delta) = fixture(&[(20, false, 101, 1), (20, false, 101, 1), (21, true, 103, 3), (20, false, 103, 1)]);
        let sale = trade(&child, p, &delta, h(30), h(32), false).unwrap();
        assert_eq!(sale.amount, 2 * (9595 - 479));
        assert_eq!(sale.items.len(), 2);
        assert_eq!(sale.items[0].order, h(30));
        assert_eq!(sale.items[1].order, h(31));
        assert!(sale.items.iter().all(|v| v.gross == 9595 && v.lots == 1));
        assert_eq!(trade(&child, p, &delta, h(31), h(32), false).unwrap().amount, sale.amount);
        let refund = trade(&child, p, &delta, h(32), h(32), true).unwrap();
        assert_eq!(refund.amount, 400);
        let next = trade(&child, p, &delta, h(33), h(33), false).unwrap();
        assert!(next.from > sale.until);
        assert!(trade(&child, p, &delta, h(33), h(32), false).is_err());
        assert!(trade(&child, p, &delta, h(30), h(33), false).is_err());
        assert!(trade(&child, p, &delta, h(30), h(32), true).is_err());
    }

    #[test]
    fn zero_fill_self_prevention_and_mixed_release_keep_distinct_items() {
        let h = Hash64::from_u64_word;
        let (child, p, delta) = fixture(&[(20, false, 100, 1), (21, false, 101, 1), (21, true, 103, 3), (21, true, 101, 1)]);
        let mixed = trade(&child, p, &delta, h(32), h(32), true).unwrap();
        assert_eq!(mixed.amount, 20900);
        assert_eq!(mixed.items.len(), 2);
        assert_eq!((mixed.items[0].order, mixed.items[0].gross), (h(30), 300));
        assert_eq!((mixed.items[1].order, mixed.items[1].gross), (h(32), 20600));
        let blocked = trade(&child, p, &delta, h(33), h(33), true).unwrap();
        assert_eq!(blocked.amount, 10100);
        assert_eq!(blocked.items.len(), 1);
        assert_eq!(blocked.items[0].order, h(33));
        assert!(trade(&child, p, &delta, h(31), h(33), false).is_err());
    }

    #[test]
    fn origin_identifies_each_new_payment_and_original_move_ordinal() {
        use crate::palw_state_v2::moe3_order::batch::settlement::Leg;
        let h = Hash64::from_u64_word;
        let (child, p, mut delta) = fixture(&[(20, false, 100, 1), (21, true, 103, 1)]);
        let sale = Leg::Continuous { taker: h(31) };
        let payment = child.market_payment_origin(p, h(7), &delta, h(30), sale).unwrap();
        let release = child.market_payment_origin(p, h(7), &delta, h(31), Leg::Improvement).unwrap();
        assert_eq!((payment.row.amount, release.row.amount), (9025, 300));
        assert_eq!((payment.move_index, release.move_index), (Some(1), Some(1)));
        assert_ne!(payment.key, release.key);
        assert!(child.market_payment_origin(p, h(6), &delta, h(30), sale).is_err());
        delta.entries.retain(|row| !matches!(row, PalwDeltaEntryV2::Payout { key, .. } if *key == payment.key));
        assert!(child.market_payment_origin(p, h(7), &delta, h(30), sale).is_err());
        assert_eq!(child.market_payment_origin(p, h(7), &delta, h(31), Leg::Improvement).unwrap(), release);
    }

    #[test]
    fn partial_or_mismatched_trade_journal_cannot_authorize_payment() {
        let h = Hash64::from_u64_word;
        for prefix in [TRADE, CLOSE, RUN, HISTORY] {
            let (child, p, mut delta) = fixture(&[(20, false, 100, 1), (21, true, 103, 1)]);
            let i = delta
                .entries
                .iter()
                .rposition(|e| matches!(e, PalwDeltaEntryV2::KernelRouteRow {table: TABLE, key, ..} if key.starts_with(prefix)))
                .unwrap();
            assert!(trade(&child, p, &delta, h(30), h(31), false).is_ok());
            delta.entries.remove(i);
            assert!(trade(&child, p, &delta, h(30), h(31), false).is_err());
        }
    }
}
