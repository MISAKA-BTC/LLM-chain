//! Listing contract. Clock values are supplied by the selected fold. The
//! admission deadline never changes the price formation or settlement time.
use super::*;

pub const ROUND_MS: u64 = 900_000;
pub const ROUNDS: u8 = 40;
pub const SWITCH_MS: u64 = ROUND_MS * ROUNDS as u64;
pub const LOCK_MS: u64 = 600_000;
pub const RANDOM_MS: u64 = 750_000;
pub const SLOT_MS: u64 = 15_000;
const SLOTS: u8 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub reference: u32,
    pub low: u32,
    pub high: u32,
    pub max_matches: u32,
}
impl Policy {
    pub fn valid(self, rules: Rules) -> bool {
        self.low > 0
            && self.low <= self.reference
            && self.reference <= self.high
            && self.high <= rules.max_tick
            && self.max_matches > 0
            && self.max_matches <= rules.max_orders
            && rules.max_orders <= 256
    }
}

/// The provider must validate the domain and supply an unbiased integer
/// below remaining. No block hash, local RNG or public future seed fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boundary {
    pub version: u8,
    pub model: Hash64,
    pub listing: Hash64,
    pub round: u8,
    pub slot: u8,
    pub remaining: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Clock {
    pub model: Hash64,
    pub listing: Hash64,
    pub opened: u64,
    pub observed: u64,
    // Count of settled rounds. 40 denotes a continuous market, never a new round.
    pub settled: u8,
    pub tested: u8,
    pub cutoff: Option<u64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Open(u8),
    Locked(u8),
    Closed(u8),
    Continuous,
}
impl Clock {
    pub fn new(model: Hash64, listing: Hash64, opened: u64) -> Result<Self, Refusal> {
        if model == Hash64::default() || listing == Hash64::default() {
            return Err(InvalidMarket);
        }
        opened.checked_add(SWITCH_MS).ok_or(Overflow)?;
        Ok(Self { model, listing, opened, observed: opened, settled: 0, tested: 0, cutoff: None })
    }
    pub fn elapsed(self) -> u64 {
        self.observed - self.opened
    }
    pub fn phase(self) -> Phase {
        if self.settled == ROUNDS {
            Phase::Continuous
        } else if self.cutoff.is_some() {
            Phase::Closed(self.settled)
        } else if self.elapsed() % ROUND_MS >= LOCK_MS {
            Phase::Locked(self.settled)
        } else {
            Phase::Open(self.settled)
        }
    }
    pub fn validate(self) -> Result<(), Refusal> {
        Self::new(self.model, self.listing, self.opened)?;
        if self.opened > self.observed || self.settled != (self.elapsed() / ROUND_MS).min(ROUNDS as u64) as u8 {
            return Err(InvalidMarket);
        }
        let offset = self.elapsed() % ROUND_MS;
        let slots = if self.settled == ROUNDS || offset < RANDOM_MS { 0 } else { 1 + ((offset - RANDOM_MS) / SLOT_MS) as u8 };
        if let Some(c) = self.cutoff {
            if self.tested == 0
                || self.tested > slots
                || c != self.settled as u64 * ROUND_MS + RANDOM_MS + (self.tested as u64 - 1) * SLOT_MS
            {
                return Err(InvalidMarket);
            }
        } else if self.tested != slots || slots == SLOTS {
            return Err(InvalidMarket);
        }
        Ok(())
    }
    /// Return a proposed clock. The caller commits it only together with
    /// the old non-empty round's settlement and release of all reservations.
    pub fn advance(self, now: u64, mut draw: impl FnMut(Boundary) -> Option<u8>) -> Result<Self, Refusal> {
        self.validate()?;
        if now < self.observed {
            return Err(OutsideQuote);
        }
        let mut next = self;
        next.observed = now;
        while next.settled < ROUNDS {
            let start = u64::from(next.settled) * ROUND_MS;
            while next.cutoff.is_none() && next.tested < SLOTS {
                let at = start + RANDOM_MS + u64::from(next.tested) * SLOT_MS;
                if at > next.elapsed() {
                    break;
                }
                let remaining = SLOTS - next.tested;
                let boundary = Boundary {
                    version: 1,
                    model: self.model,
                    listing: self.listing,
                    round: next.settled,
                    slot: next.tested,
                    remaining,
                };
                let sample = if remaining == 1 { 0 } else { draw(boundary).unwrap_or(0) };
                if sample >= remaining {
                    return Err(InvalidMarket);
                }
                next.tested += 1;
                if sample == 0 {
                    next.cutoff = Some(at);
                }
            }
            if next.elapsed() < start + ROUND_MS {
                break;
            }
            next.settled += 1;
            next.tested = 0;
            next.cutoff = None;
        }
        next.validate()?;
        Ok(next)
    }
    pub fn admits(self, round: u8, cancel: bool) -> bool {
        match self.phase() {
            Phase::Open(r) => r == round,
            Phase::Locked(r) => !cancel && r == round,
            _ => false,
        }
    }
}
impl Book {
    pub fn listing(clock: Clock, rules: Rules) -> Result<Self, Refusal> {
        clock.validate()?;
        if clock.settled == ROUNDS {
            return Err(OutsideQuote);
        }
        let mut b = Self::open(clock.model, 0, rules)?;
        b.period = u64::from(clock.settled);
        Ok(b)
    }
    pub fn submit_listing(
        &mut self,
        clock: Clock,
        policy: Policy,
        id: Hash64,
        order: Limit,
        creator: Creator,
    ) -> Result<Assets, Refusal> {
        clock.validate()?;
        if self.model != clock.model
            || self.period != u64::from(clock.settled)
            || !clock.admits(clock.settled, false)
            || !policy.valid(self.rules)
            || !(policy.low..=policy.high).contains(&order.tick)
        {
            return Err(OutsideQuote);
        }
        self.admit_timed(clock.elapsed(), id, order, creator, ROUND_MS)
    }
    pub fn cancel_listing(&mut self, clock: Clock, id: Hash64, owner: Hash64) -> Result<Assets, Refusal> {
        clock.validate()?;
        if clock.model != self.model || self.period != u64::from(clock.settled) || !clock.admits(clock.settled, true) {
            return Err(OutsideQuote);
        }
        self.cancel_owner(id, owner)
    }
    pub fn clear_listing(
        &self,
        next: Clock,
        policy: Policy,
        market: MarketAmounts,
        creator: Creator,
        eligible: impl Fn(Hash64, Hash64) -> bool,
    ) -> Result<Clearing, Refusal> {
        next.validate()?;
        if next.model != self.model || u64::from(next.settled) <= self.period || !policy.valid(self.rules) {
            return Err(OutsideQuote);
        }
        self.clear_timed(next.elapsed(), market, creator, eligible, ROUND_MS, policy.low, policy.high)
    }
    /// Indicative only. Aggregate publication deliberately has no order IDs.
    pub fn indication(&self, policy: Policy, market: MarketAmounts, creator: Creator) -> Result<(Option<u32>, u64), Refusal> {
        Self::indication_from_levels(self.rules, policy, market, creator, self.totals())
    }

    /// Read-only publication uses the same price selection as a full book.
    /// The caller removes expired volume from a validated reservation index.
    pub(crate) fn indication_from_levels(
        rules: Rules,
        policy: Policy,
        market: MarketAmounts,
        creator: Creator,
        levels: &BTreeMap<u32, (u64, u64)>,
    ) -> Result<(Option<u32>, u64), Refusal> {
        rules.validate()?;
        if !policy.valid(rules) || levels.len() > rules.max_orders as usize {
            return Err(InvalidMarket);
        }
        if levels.is_empty() {
            return Ok((None, 0));
        }
        let mut left = rules.max_lots;
        for &(bids, asks) in levels.values() {
            left = left.checked_sub(bids).and_then(|n| n.checked_sub(asks)).ok_or(InvalidMarket)?;
        }
        let c = engine::select_band(market, rules, creator, levels, policy.low, policy.high)?;
        let n = c.m + c.n;
        Ok(((n > 0).then_some(c.tick), n))
    }
}
