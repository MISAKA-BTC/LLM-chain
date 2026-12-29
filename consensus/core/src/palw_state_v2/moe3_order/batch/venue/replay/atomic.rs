//! A continuous taker writes its maker changes, its own history, two
//! indexes per trade, one optional settlement, then the new FIFO counter.
//! Validate this whole batch on either edge. No historical maker scan.
use super::*;

fn read_row<T: borsh::BorshDeserialize>(bytes: Option<&[u8]>) -> ResultV<T> {
    borsh::from_slice(bytes.ok_or_else(bad)?).map_err(|_| bad())
}

#[derive(Default)]
struct Settlement {
    makers: Vec<(Hash64, u64, u64, u64, u64)>,
    taker: Option<(Hash64, History, Creator)>,
    mirror: Option<Hash64>,
    fills: Vec<TradeRow>,
    lots: u64,
    gross: u64,
    burn: u64,
    creator: u64,
    closed: bool,
}

impl Settlement {
    fn history(&mut self, r: &Route, order: Hash64, old: Option<&[u8]>, next: History) -> ResultV<()> {
        if self.taker.is_some() {
            return Err(bad());
        }
        let (_, _, profile): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        if let Some(raw) = old {
            let prior: History = read_row(Some(raw))?;
            let lots = next.1.1.checked_sub(prior.1.1).ok_or_else(bad)?;
            let gross = next.1.2.checked_sub(prior.1.2).ok_or_else(bad)?;
            if lots == 0 {
                // Cancellation or expiry releases the residual, without a fill.
                if gross != 0 || !matches!(next.2.3, 2 | 3) || !self.makers.is_empty() {
                    return Err(bad());
                }
            } else {
                if self.makers.len() >= profile.listing.ok_or_else(bad)?.max_matches as usize {
                    return Err(bad());
                }
                let burn = next.2.0.checked_sub(prior.2.0).ok_or_else(bad)?;
                let creator = next.2.1.checked_sub(prior.2.1).ok_or_else(bad)?;
                self.makers.push((order, lots, gross, burn, creator));
            }
        } else {
            let final_row = read::<History>(r, HISTORY, order)?.ok_or_else(bad)?;
            let rate = audit::history_terms(r, profile, order, final_row)?;
            self.taker = Some((order, next, rate));
        }
        Ok(())
    }

    fn trade(&mut self, pair: &[u8], bytes: &[u8]) -> ResultV<()> {
        let (first, second) = pair.split_at_checked(64).ok_or_else(bad)?;
        let (a, b) = (id(first)?, id(second)?);
        let (order, taker, rate) = self.taker.ok_or_else(bad)?;
        if self.closed {
            return Err(bad());
        }
        if let Some(maker) = self.mirror.take() {
            // The per-row replay check compares both payloads against the
            // immutable selected mirror. Here require both writes to exist.
            return if (a, b) == (maker, order) { Ok(()) } else { Err(bad()) };
        }
        let (_, owner, rank, ordinal, fill): (Hash64, Hash64, u64, u32, TradeRow) = read_row(Some(bytes))?;
        let i = self.fills.len();
        let net = rate.fees(fill.paid).net;
        let (incoming, resting) = if taker.0.2 { (fill.paid, net) } else { (net, fill.paid) };
        // Use cumulative fee differences on both sides. The seller's
        // rounding remainder can span many takers, even across blocks.
        let &(maker, lots, gross, burn, creator) = self.makers.get(i).ok_or_else(bad)?;
        let next = self.gross.checked_add(incoming).ok_or_else(bad)?;
        let before = rate.fees(self.gross);
        let after = rate.fees(next);
        if (a, b) != (order, fill.maker)
            || owner != order
            || rank != taker.2.2
            || ordinal as usize != i
            || (maker, lots, gross) != (b, fill.lots, resting)
            || after.burn.checked_sub(before.burn).and_then(|v| v.checked_add(burn)) != Some(fill.burn)
            || after.registrant.checked_sub(before.registrant).and_then(|v| v.checked_add(creator)) != Some(fill.creator)
        {
            return Err(bad());
        }
        self.lots = self.lots.checked_add(fill.lots).ok_or_else(bad)?;
        self.gross = next;
        self.burn = self.burn.checked_add(fill.burn).ok_or_else(bad)?;
        self.creator = self.creator.checked_add(fill.creator).ok_or_else(bad)?;
        self.fills.push(fill);
        self.mirror = Some(b);
        Ok(())
    }

    fn close(&mut self, receipt: Receipt) -> ResultV<()> {
        let (_, taker, rate) = self.taker.ok_or_else(bad)?;
        let tick = self.fills.first().ok_or_else(bad)?.tick;
        let price = u64::from(tick).checked_mul(rate.fees(100).net).ok_or_else(bad)?;
        if self.closed
            || self.mirror.is_some()
            || receipt.0.1 != taker.0.0
            || receipt.1 != (price, self.lots, 0, self.burn, self.creator)
            || receipt.2 != continuous::trade_root(&self.fills)?
        {
            return Err(bad());
        }
        self.closed = true;
        Ok(())
    }

    fn finish(&self, model: Hash64, rank: u64) -> ResultV<()> {
        let (_, taker, _) = self.taker.ok_or_else(bad)?;
        if self.mirror.is_some()
            || self.fills.len() != self.makers.len()
            || self.closed != !self.fills.is_empty()
            || (model, rank) != (taker.0.0, taker.2.2)
            || (self.lots, self.gross) != (taker.1.1, taker.1.2)
        {
            return Err(bad());
        }
        Ok(())
    }
}

// The writer records OPEN -> RANK -> HISTORY for each resting order.
// A fully executed incoming order never enters the book. At most one
// edit is pending even when a maker fills repeatedly in the same block.
struct Edit {
    order: Hash64,
    before: Option<Pending>,
    after: Option<Pending>,
    ranks: Option<(Option<Rank>, Option<Rank>)>,
}

fn optional<T: borsh::BorshDeserialize>(raw: Option<&[u8]>) -> ResultV<Option<T>> {
    raw.map(|v| read_row(Some(v))).transpose()
}

fn resting_row(row: Option<Pending>, rank: Option<Rank>, history: Option<History>) -> ResultV<()> {
    match (row, rank, history) {
        (None, None, None) => Ok(()),
        (None, None, Some(h)) if h.2.3 != 0 => Ok(()),
        (Some(p), Some(k), Some(h))
            if p.0 == (h.0.0, h.0.1, CONTINUOUS, h.0.2)
                && p.1.0 == h.0.3
                && p.1.1 != 0
                && p.1.1.checked_add(h.1.1) == Some(h.1.0)
                && k == (h.2.2, h.1.0, h.1.2)
                && h.2.3 == 0 =>
        {
            Ok(())
        }
        _ => Err(bad()),
    }
}

pub(in crate::palw_state_v2::moe3_order::batch) fn check_batch(child: &PalwChainStateV2, entries: &[PalwDeltaEntryV2]) -> ResultV<()> {
    let mut batch = Settlement::default();
    let mut edit: Option<Edit> = None;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if let Some(raw) = key.strip_prefix(OPEN) {
            let before: Option<Pending> = optional(old.as_deref())?;
            let after: Option<Pending> = optional(new.as_deref())?;
            if before.or(after).is_some_and(|row| row.0.2 == CONTINUOUS) {
                if edit.is_some() {
                    return Err(bad());
                }
                edit = Some(Edit { order: id(raw)?, before, after, ranks: None });
            }
        } else if let Some(raw) = key.strip_prefix(RANK) {
            let e = edit.as_mut().ok_or_else(bad)?;
            if e.order != id(raw)? || e.ranks.is_some() {
                return Err(bad());
            }
            e.ranks = Some((optional(old.as_deref())?, optional(new.as_deref())?));
        } else if let Some(raw) = key.strip_prefix(HISTORY) {
            let order = id(raw)?;
            let next: History = read_row(new.as_deref())?;
            if let Some(e) = edit.take() {
                if e.order != order {
                    return Err(bad());
                }
                let (before, after) = e.ranks.ok_or_else(bad)?;
                resting_row(e.before, before, optional(old.as_deref())?)?;
                resting_row(e.after, after, Some(next))?;
            } else if old.is_some() || !matches!(next.2.3, 1 | 4) {
                return Err(bad());
            }
            batch.history(db(child)?, order, old.as_deref(), next)?;
        } else if let Some(pair) = key.strip_prefix(TRADE) {
            batch.trade(pair, new.as_deref().ok_or_else(bad)?)?;
        } else if key.starts_with(CLOSE) {
            let receipt: Receipt = read_row(new.as_deref())?;
            if receipt.0.2 == CONTINUOUS {
                batch.close(receipt)?;
            }
        } else if key.starts_with(RUN) && old.is_some() {
            let (clock, rank): State = read_row(new.as_deref())?;
            batch.finish(clock.model, rank)?;
            batch = Settlement::default();
        }
    }
    if edit.is_some() || batch.taker.is_some() || !batch.makers.is_empty() {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maker_replay_compares_intermediate_priority_lots_fees_and_release() {
        let h = Hash64::from_u64_word;
        let open: Pending = ((h(1), h(2), CONTINUOUS, true), (10, 2, 500, 1000), (12, false));
        let history: History = ((h(1), h(2), true, 10), (3, 1, 1000, 0, 0), (50, 0, 7, 0));
        resting_row(Some(open), Some((7, 3, 1000)), Some(history)).unwrap();
        for rank in [None, Some((8, 3, 1000)), Some((7, 2, 1000)), Some((7, 3, 999))] {
            assert!(resting_row(Some(open), rank, Some(history)).is_err());
        }
        assert!(resting_row(None, None, Some(history)).is_err());
        let mut cancelled = history;
        cancelled.2.3 = 2;
        cancelled.1.3 = 2000;
        resting_row(None, None, Some(cancelled)).unwrap();
        assert!(accounted(cancelled, 1));
        cancelled.1.3 -= 1;
        assert!(!accounted(cancelled, 1));
    }

    #[test]
    fn continuous_replay_requires_both_trade_indexes_close_and_final_rank() {
        let h = Hash64::from_u64_word;
        let (order, maker, model, block) = (h(1), h(2), h(3), h(4));
        let rate = Creator::Genesis;
        let buyer = rate.fees(1000);
        let seller = rate.fees(buyer.net);
        let fill = TradeRow {
            maker,
            buyer: h(5),
            seller: h(6),
            tick: 10,
            lots: 1,
            paid: 1000,
            proceeds: seller.net,
            burn: buyer.burn + seller.burn,
            creator: 0,
        };
        let row: History = ((model, h(5), true, 10), (1, 1, 1000, 0, 0), (buyer.burn, 0, 2, 1));
        let open = || Settlement {
            taker: Some((order, row, rate)),
            makers: vec![(maker, 1, buyer.net, seller.burn, 0)],
            ..Default::default()
        };
        let fwd = [order.as_byte_slice().as_slice(), maker.as_byte_slice().as_slice()].concat();
        let rev = [maker.as_byte_slice().as_slice(), order.as_byte_slice().as_slice()].concat();
        let bytes = |trade| borsh::to_vec(&(block, order, 2u64, 0u32, trade)).unwrap();
        let close: Receipt = (
            (block, model, CONTINUOUS, h(7)),
            (10 * rate.fees(100).net, 1, 0, fill.burn, 0),
            continuous::trade_root(&[fill]).unwrap(),
        );
        let mut b = open();
        assert!(b.finish(model, 2).is_err());
        assert!(open().trade(&fwd, &bytes(TradeRow { burn: fill.burn - 1, creator: 1, ..fill })).is_err());
        b.trade(&fwd, &bytes(fill)).unwrap();
        assert!(b.close(close).is_err());
        b.trade(&rev, &bytes(fill)).unwrap();
        assert!(b.finish(model, 2).is_err());
        let mut forged = close;
        forged.1.3 += 1;
        assert!(b.close(forged).is_err());
        b.close(close).unwrap();
        assert!(b.close(close).is_err());
        assert!(b.finish(model, 3).is_err());
        b.finish(model, 2).unwrap();
    }
}
