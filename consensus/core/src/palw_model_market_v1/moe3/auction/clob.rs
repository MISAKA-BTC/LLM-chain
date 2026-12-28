//! Selected-order limit matching. Only authenticated and funded instructions
//! enter this book. The caller journals debit, owner nonce and outputs together.
use super::*;
use crate::palw_model_market_v1::PalwModelFeeSplitV1;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Resting {
    pub order: Limit,
    pub deadline: u64,
    pub priority: u64,
    pub left: u64,
    pub gross: u64,
}
impl Resting {
    pub fn held(self, rules: Rules) -> Result<Assets, Refusal> {
        if self.left == 0 {
            return Ok(Assets::default());
        }
        Limit { lots: self.left, ..self.order }.reservation(rules)
    }
    fn rank(&self) -> (u32, u64) {
        let tick = self.order.tick;
        (if self.order.side == Side::Buy { u32::MAX - tick } else { tick }, self.priority)
    }
    fn apply(&mut self, qty: u64, gross: u64, c: Creator, initial: Option<&PalwModelFeeSplitV1>) -> Result<(u64, u64), Refusal> {
        let previous = self.gross;
        self.gross = self.gross.checked_add(gross).ok_or(Overflow)?;
        self.left = self.left.checked_sub(qty).ok_or(InvalidMarket)?;
        // The first bid fill already priced this exact leg. Partial orders
        // still use the difference of cumulative fees, including both floors.
        let new = if previous == 0 { initial.copied().unwrap_or_else(|| c.fees(gross)) } else { c.fees(self.gross) };
        if new.burn + new.registrant > self.order.max_fee {
            return Err(OutsideQuote);
        }
        if previous == 0 {
            return Ok((new.burn, new.registrant));
        }
        let old = c.fees(previous);
        Ok((new.burn - old.burn, new.registrant - old.registrant))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Match {
    pub maker: Hash64,
    pub buyer: Hash64,
    pub seller: Hash64,
    pub tick: u32,
    pub lots: u64,
    pub paid: u64,
    pub proceeds: u64,
    pub burn: u64,
    pub creator: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Execution {
    pub fills: Vec<Match>,
    pub released: Assets,
    pub self_cancel: bool,
    pub residual: Option<Resting>,
}
// At most 256 orders (private listing policy). Worst first so that
// consuming the best price-time prefix is a single truncate. Only ranking
// keys and IDs move, never the owner, fees or original reservation records.
type Queue = Vec<((u32, u64), Hash64)>;
#[derive(Clone, Debug, Default)]
pub struct Clob {
    live: BTreeMap<Hash64, Resting>,
    bids: Queue,
    asks: Queue,
    // Public depth is read from the reservation ledger. Only materialize
    // the local inspection view on demand, outside the matching path.
    levels: OnceLock<BTreeMap<(bool, u32), u64>>,
    volume: u64,
    last: u64,
}
impl PartialEq for Clob {
    fn eq(&self, other: &Self) -> bool {
        // Reading an inspection view must never change book equality.
        self.last == other.last
            && self.volume == other.volume
            && self.bids == other.bids
            && self.asks == other.asks
            && self.live == other.live
    }
}
impl Eq for Clob {}

/// A preview holds the only mutable reference to this exact book. Dropping
/// it on a ledger refusal releases the borrow without publishing any change.
/// The fills already contain the full maker prefix; only its tail may be partial.
#[must_use]
pub(crate) struct Staged<'a> {
    book: &'a mut Clob,
    id: Hash64,
    buy: bool,
    priority: u64,
    out: Execution,
    partial: Option<Resting>,
}

impl Staged<'_> {
    pub(crate) fn execution(&self) -> &Execution {
        &self.out
    }

    pub(crate) fn priority(&self) -> u64 {
        self.priority
    }

    pub(crate) fn projected_len(&self) -> usize {
        self.out.resulting_len(self.book.live.len(), self.partial.is_some())
    }

    pub(crate) fn commit(self) -> Execution {
        let Self { book, id, buy, priority, out, partial } = self;
        book.levels.take();
        let n = out.fills.len() - usize::from(partial.is_some());
        if n != 0 {
            let makers = if buy { &mut book.asks } else { &mut book.bids };
            makers.truncate(makers.len() - n);
            for fill in &out.fills[..n] {
                let r = book.live.remove(&fill.maker).expect("executed maker");
                book.volume -= r.left;
            }
        }
        if let Some(r) = partial {
            let fill = &out.fills[n];
            *book.live.get_mut(&fill.maker).expect("live partial") = r;
            book.volume -= fill.lots;
        }
        book.last = priority;
        if let Some(r) = out.residual {
            book.live.insert(id, r);
            book.index(id, &r);
        }
        out
    }
}

impl Execution {
    fn resulting_len(&self, before: usize, partial: bool) -> usize {
        before - self.fills.len() + usize::from(partial) + usize::from(self.residual.is_some())
    }
}

impl Clob {
    pub fn orders(&self) -> &BTreeMap<Hash64, Resting> {
        &self.live
    }
    pub fn levels(&self) -> &BTreeMap<(bool, u32), u64> {
        self.levels.get_or_init(|| {
            let mut depth = BTreeMap::new();
            for row in self.live.values() {
                *depth.entry((row.order.side == Side::Buy, row.order.tick)).or_default() += row.left;
            }
            depth
        })
    }
    pub fn last(&self) -> u64 {
        self.last
    }
    pub fn best(&self) -> (Option<u32>, Option<u32>) {
        (self.bids.last().map(|&((p, _), _)| u32::MAX - p), self.asks.last().map(|&((p, _), _)| p))
    }
    pub fn restore(rules: Rules, c: Creator, last: u64, rows: impl IntoIterator<Item = (Hash64, Resting)>) -> Result<Self, Refusal> {
        rules.validate()?;
        let mut book = Self { last, ..Default::default() };
        let mut ranks = std::collections::BTreeSet::new();
        for (id, r) in rows {
            r.order.checked(rules, c)?;
            let limit = r.order;
            let done = limit.lots.checked_sub(r.left).ok_or(InvalidMarket)?;
            let unit = if limit.side == Side::Buy { 100 } else { c.fees(100).net };
            let (lo, hi) = if limit.side == Side::Buy { (1, limit.tick) } else { (limit.tick, rules.max_tick) };
            if r.left == 0
                || r.priority == 0
                || r.priority > last
                || !ranks.insert(r.priority)
                || r.gross % unit != 0
                || !(done * u64::from(lo)..=done * u64::from(hi)).contains(&(r.gross / unit))
                || book.live.len() >= rules.max_orders as usize
                || r.left > rules.max_lots - book.volume
            {
                return Err(InvalidMarket);
            }
            // Recovery has a complete validated input stream. Append now
            // and sort each queue once instead of shifting every prefix.
            let queue = if limit.side == Side::Buy { &mut book.bids } else { &mut book.asks };
            queue.push((r.rank(), id));
            if book.live.insert(id, r).is_some() {
                return Err(InvalidMarket);
            }
            book.volume += r.left;
        }
        // Unique priorities make this exactly the incremental ranking.
        book.bids.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        book.asks.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        if let (Some(b), Some(a)) = book.best()
            && b >= a
        {
            return Err(InvalidMarket);
        }
        Ok(book)
    }
    fn index(&mut self, id: Hash64, r: &Resting) {
        let buy = r.order.side == Side::Buy;
        let queue = if buy { &mut self.bids } else { &mut self.asks };
        let rank = r.rank();
        // A new priority is always later than every order at the same tick.
        let pos = queue.partition_point(|((price, _), _)| *price > rank.0);
        queue.insert(pos, (rank, id));
        self.volume += r.left;
    }
    fn remove(&mut self, id: Hash64) -> Resting {
        let r = self.live.remove(&id).expect("live order");
        let buy = r.order.side == Side::Buy;
        let queue = if buy { &mut self.bids } else { &mut self.asks };
        let rank = r.rank();
        let pos = queue.partition_point(|(key, _)| *key > rank);
        let removed = queue.remove(pos);
        debug_assert_eq!(removed, (rank, id));
        self.levels.take();
        self.volume -= r.left;
        r
    }
    pub fn cancel(&mut self, id: Hash64, owner: Hash64) -> Result<Resting, Refusal> {
        if !self.live.get(&id).is_some_and(|r| r.order.owner == owner) {
            return Err(OutsideQuote);
        }
        Ok(self.remove(id))
    }
    pub fn expire(&mut self, now: u64, daa: u64) -> Vec<(Hash64, Resting)> {
        // BTreeMap iteration preserves the ID order of releases. Compact
        // each price queue once, even if a clock jump empties the book.
        let mut expired = Vec::new();
        let live = &mut self.live;
        let volume = &mut self.volume;
        live.retain(|&id, row| {
            if row.order.expires_ms >= now && row.deadline >= daa {
                return true;
            }
            *volume -= row.left;
            expired.push((id, *row));
            false
        });
        if !expired.is_empty() {
            self.levels.take();
            self.bids.retain(|(_, id)| live.contains_key(id));
            self.asks.retain(|(_, id)| live.contains_key(id));
        }
        expired
    }
    /// Stage at most max_matches maker edits. A failure (including the next
    /// crossing beyond that budget) leaves every original rank and lot intact.
    pub fn submit(
        &mut self,
        rules: Rules,
        c: Creator,
        cap: u32,
        id: Hash64,
        order: Limit,
        deadline: u64,
        now: u64,
        daa: u64,
        eligible: impl Fn(Hash64) -> bool,
    ) -> Result<Execution, Refusal> {
        Ok(self.stage(rules, c, cap, id, order, deadline, now, daa, eligible)?.commit())
    }

    pub(crate) fn stage(
        &mut self,
        rules: Rules,
        c: Creator,
        cap: u32,
        id: Hash64,
        order: Limit,
        deadline: u64,
        now: u64,
        daa: u64,
        eligible: impl Fn(Hash64) -> bool,
    ) -> Result<Staged<'_>, Refusal> {
        if self.live.contains_key(&id) {
            return Err(OutsideQuote);
        }
        let taker = Self::validate_taker(rules, c, cap, order, deadline, now, daa, self.last, &eligible)?;
        let (out, partial) = self.plan(rules, c, cap, taker, now, daa, eligible)?;
        Ok(Staged { book: self, id, buy: order.side == Side::Buy, priority: taker.priority, out, partial })
    }

    /// The selected-parent preview has no transaction ID yet. Use the same
    /// maker walk, fee checks and residual capacity as the executing fold.
    pub(crate) fn projected_len(
        &self,
        rules: Rules,
        c: Creator,
        cap: u32,
        order: Limit,
        deadline: u64,
        now: u64,
        daa: u64,
    ) -> Result<usize, Refusal> {
        let taker = Self::validate_taker(rules, c, cap, order, deadline, now, daa, self.last, |_| true)?;
        let (out, partial) = self.plan(rules, c, cap, taker, now, daa, |_| true)?;
        Ok(out.resulting_len(self.live.len(), partial.is_some()))
    }

    fn validate_taker(
        rules: Rules,
        c: Creator,
        cap: u32,
        order: Limit,
        deadline: u64,
        now: u64,
        daa: u64,
        last: u64,
        eligible: impl Fn(Hash64) -> bool,
    ) -> Result<Resting, Refusal> {
        order.checked(rules, c)?;
        if order.expires_ms < now || deadline < daa || !eligible(order.owner) || cap == 0 || cap > rules.max_orders {
            return Err(OutsideQuote);
        }
        Ok(Resting { order, deadline, priority: last.checked_add(1).ok_or(Overflow)?, left: order.lots, gross: 0 })
    }

    fn plan(
        &self,
        rules: Rules,
        c: Creator,
        cap: u32,
        mut taker: Resting,
        now: u64,
        daa: u64,
        eligible: impl Fn(Hash64) -> bool,
    ) -> Result<(Execution, Option<Resting>), Refusal> {
        let order = taker.order;
        let buy = order.side == Side::Buy;
        let queue = if buy { &self.asks } else { &self.bids };
        // Only the final maker may be partially consumed. Do not duplicate
        // the entire fill list or invalidate its time/price index.
        let mut partial = None;
        let mut out = Execution { fills: vec![], released: Assets::default(), self_cancel: false, residual: None };
        let mut remaining_orders = self.live.len();
        for &((price, _), maker) in queue.iter().rev() {
            if taker.left == 0 {
                break;
            }
            if !crosses(buy, order.tick, price) {
                break;
            }
            let k = if buy { price } else { u32::MAX - price };
            let mut other = self.live[&maker];
            if other.order.owner == order.owner {
                out.self_cancel = true;
                out.released = taker.held(rules)?;
                break;
            }
            if out.fills.len() >= cap as usize || other.order.expires_ms < now || other.deadline < daa || !eligible(other.order.owner)
            {
                return Err(OutsideQuote);
            }
            let lots = taker.left.min(other.left);
            let paid = lots * u64::from(k) * 100;
            let buyer_fees = c.fees(paid);
            let gross = buyer_fees.net;
            let (bid, ask) = if buy { (&mut taker, &mut other) } else { (&mut other, &mut taker) };
            let (bb, bc) = bid.apply(lots, paid, c, Some(&buyer_fees))?;
            let (sb, sc) = ask.apply(lots, gross, c, None)?;
            let burn = bb + sb;
            let creator = bc + sc;
            let proceeds = gross.checked_sub(sb + sc).ok_or(InvalidMarket)?;
            if proceeds.checked_add(burn).and_then(|v| v.checked_add(creator)) != Some(paid) {
                return Err(InvalidMarket);
            }
            out.fills.push(Match {
                maker,
                buyer: bid.order.owner,
                seller: ask.order.owner,
                tick: k,
                lots,
                paid,
                proceeds,
                burn,
                creator,
            });
            remaining_orders -= usize::from(other.left == 0);
            if other.left != 0 {
                partial = Some(other);
            }
        }
        if buy {
            let improvement = (order.lots - taker.left) * 100 * u64::from(order.tick) - taker.gross;
            out.released.sompi = out.released.sompi.checked_add(improvement).ok_or(Overflow)?;
        }
        if !out.self_cancel && taker.left != 0 {
            check_capacity(rules, remaining_orders, self.volume - (order.lots - taker.left), taker.left)?;
            out.residual = Some(taker);
        }
        Ok((out, partial))
    }
}

fn crosses(buy: bool, limit: u32, maker_rank: u32) -> bool {
    maker_rank <= if buy { limit } else { u32::MAX - limit }
}

fn check_capacity(rules: Rules, count: usize, volume: u64, left: u64) -> Result<(), Refusal> {
    if count >= rules.max_orders as usize || volume > rules.max_lots - left {
        return Err(OutsideQuote);
    }
    Ok(())
}
