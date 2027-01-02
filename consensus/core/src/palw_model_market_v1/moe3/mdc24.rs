//! RFC-0016 MDC-24. Mainnet v4 fixes the monetary terms in Trial::MAINNET_V4.
//! Canonical order and finality are determined by the selected-state fold.
//! A regular award consumes its allowance only when funding is reserved.
#[cfg(test)]
use super::auction::Clearing;
use super::{Allocation, Refusal, allocate_coinbase};
use crate::Hash64;
use Refusal::{InvalidMarket, OutsideQuote, Overflow};
use borsh::{BorshDeserialize, BorshSerialize};
use std::collections::{BTreeMap, BTreeSet};

pub mod checkpoint;
pub mod opening;
pub const TICK: u64 = 120_000;
pub const HORIZON: u64 = 720;
/// The independent reservation and issue windows are seven consensus days.
pub const WINDOW_TICKS: u64 = 7 * HORIZON;
pub const WINDOW: u64 = WINDOW_TICKS * TICK;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Profile {
    pub base_7_days: u64,
    pub supply_limit: u64,
    pub max_records: u32,
}

impl Profile {
    pub(crate) fn window_cap(self) -> Result<u64, Refusal> {
        self.base_7_days.checked_mul(5).ok_or(Overflow)
    }
}

/// Relative times allow the authenticated opening window to precede the cut.
#[derive(Clone, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Window {
    rows: BTreeMap<i64, u64>,
    total: u64,
}

impl Window {
    fn advance(&mut self, ms: i64) {
        while let Some((&t, &amount)) = self.rows.first_key_value() {
            if t > ms - WINDOW as i64 {
                break;
            }
            self.total -= amount;
            self.rows.pop_first();
        }
    }
    fn add(&mut self, ms: i64, amount: u64, profile: Profile) -> Result<(), Refusal> {
        if amount == 0 || (self.rows.len() >= profile.max_records as usize && !self.rows.contains_key(&ms)) {
            return Err(OutsideQuote);
        }
        let next = self.total.checked_add(amount).ok_or(Overflow)?;
        if next > profile.window_cap()? {
            return Err(OutsideQuote);
        }
        *self.rows.entry(ms).or_default() += amount;
        self.total = next;
        Ok(())
    }
    pub fn total(&self) -> u64 {
        self.total
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, BorshSerialize, BorshDeserialize)]
pub struct BurnId {
    pub transaction: Hash64,
    pub leg: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: Hash64,
    pub work: Hash64,
    pub ticket: Hash64,
    pub recipient: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
enum Status {
    Pending,
    Issued,
    Forfeited,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Obligation {
    source: Source,
    deadline: u64,
    amount: u64,
    period: u64,
    base: u64,
    debits: Vec<(u64, u64)>,
    status: Status,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Generation {
    amount: u128,
    consumed: u128,
    expired: u128,
    available: u128,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Ledger {
    profile: Profile,
    ms: u64,
    base_used: u64,
    extra_budget: u64,
    extra_used: u64,
    generation: BTreeMap<u64, Generation>,
    remainder: u8,
    generated: u128,
    consumed: u128,
    expired: u128,
    burns: BTreeSet<BurnId>,
    obligations: BTreeMap<Hash64, Obligation>,
    tickets: BTreeSet<Hash64>,
    works: BTreeSet<Hash64>,
    reserved: Window,
    issued: Window,
    outstanding: u64,
    total_issued: u64,
}

fn cumulative(total: u128, part: u64, n: u64) -> u128 {
    let n = u128::from(n);
    let p = u128::from(part);
    total / n * p + (total % n) * p / n
}

impl Ledger {
    /// Fresh genesis only. A migration cannot silently start with empty windows.
    pub fn genesis(profile: Profile) -> Result<Self, Refusal> {
        if profile.base_7_days < WINDOW_TICKS
            || profile.window_cap().is_err()
            || profile.max_records == 0
            || profile.supply_limit == 0
        {
            return Err(InvalidMarket);
        }
        Ok(Self {
            profile,
            ms: 0,
            base_used: 0,
            extra_budget: 0,
            extra_used: 0,
            generation: BTreeMap::new(),
            remainder: 0,
            generated: 0,
            consumed: 0,
            expired: 0,
            burns: BTreeSet::new(),
            obligations: BTreeMap::new(),
            tickets: BTreeSet::new(),
            works: BTreeSet::new(),
            reserved: Window::default(),
            issued: Window::default(),
            outstanding: 0,
            total_issued: 0,
        })
    }
    pub fn base(&self) -> u64 {
        let k = self.ms / TICK % WINDOW_TICKS;
        let a = u128::from(self.profile.base_7_days);
        (cumulative(a, k + 1, WINDOW_TICKS) - cumulative(a, k, WINDOW_TICKS)) as u64
    }
    pub fn extra(&self) -> u64 {
        self.extra_budget
    }
    pub fn credit(&self) -> (u128, u128, u128, u8) {
        (self.generated, self.consumed, self.expired, self.remainder)
    }
    pub fn balances(&self) -> (u64, u64) {
        (self.outstanding, self.total_issued)
    }
    pub fn windows(&self) -> (u64, u64) {
        (self.reserved.total(), self.issued.total())
    }

    /// Advance before processing the current block. No loop over skipped ticks.
    pub fn advance(&mut self, ms: u64) -> Result<(), Refusal> {
        let time = i64::try_from(ms).map_err(|_| Overflow)?;
        if ms < self.ms {
            return Err(OutsideQuote);
        }
        let old = self.ms / TICK;
        self.ms = ms;
        self.reserved.advance(time);
        self.issued.advance(time);
        let k = ms / TICK;
        if old == k {
            return Ok(());
        }
        self.base_used = 0;
        self.extra_used = 0;
        let mut due = 0;
        self.generation.retain(|&i, g| {
            let age = k - i;
            let past = cumulative(g.amount, (age - 1).min(HORIZON), HORIZON);
            self.expired += past - g.consumed - g.expired;
            g.expired = past - g.consumed;
            g.available = cumulative(g.amount, age.min(HORIZON), HORIZON) - past;
            due += g.available;
            age <= HORIZON
        });
        self.extra_budget = due.min(4 * u128::from(self.base())) as u64;
        Ok(())
    }

    /// One consolidated leg of a *settled* batch transaction. Neither creator
    /// revenue nor any internal market purchase enters this function.
    #[cfg(test)]
    fn record_settled(
        &mut self,
        id: BurnId,
        clearing: &Clearing,
        posted_burn: u64,
        finalized: bool,
        mature: bool,
    ) -> Result<(), Refusal> {
        if !finalized || !mature || clearing.tick.is_none() || posted_burn == 0 || posted_burn != clearing.burn {
            return Err(OutsideQuote);
        }
        self.credit_burn(id, posted_burn)
    }

    pub(crate) fn has_burn(&self, id: BurnId) -> bool {
        self.burns.contains(&id)
    }

    pub(crate) fn credit_burn(&mut self, id: BurnId, burn: u64) -> Result<(), Refusal> {
        if burn == 0 || self.burns.len() >= self.profile.max_records as usize || self.burns.contains(&id) {
            return Err(OutsideQuote);
        }
        let scaled = u128::from(burn) * 4 + u128::from(self.remainder);
        let amount = scaled / 5;
        let generated = self.generated.checked_add(amount).ok_or(Overflow)?;
        self.burns.insert(id);
        self.remainder = (scaled % 5) as u8;
        self.generated = generated;
        self.generation.entry(self.ms / TICK).or_default().amount += amount;
        Ok(())
    }

    pub fn available(&self) -> u64 {
        let budget = self.base() - self.base_used + (self.extra_budget - self.extra_used);
        budget
            .min(self.profile.supply_limit - self.outstanding - self.total_issued)
            .min(self.profile.window_cap().unwrap_or(0).saturating_sub(self.reserved.total()))
    }

    /// The caller supplies the lesser of work entitlement and all applicable
    /// model, claim and bond limits. Never silently shrink a committed award.
    pub fn reserve(
        &mut self,
        source: Source,
        amount: u64,
        work_cap: u64,
        deadline_ms: u64,
        weights: &[(Hash64, u128)],
    ) -> Result<Allocation, Refusal> {
        if amount == 0
            || amount > work_cap
            || amount > self.available()
            || deadline_ms < self.ms
            || self.obligations.len() >= self.profile.max_records as usize
            || self.obligations.contains_key(&source.id)
            || self.works.contains(&source.work)
            || self.tickets.contains(&source.ticket)
        {
            return Err(OutsideQuote);
        }
        let allocation = allocate_coinbase(amount.into(), work_cap.into(), weights)?;
        let base = amount.min(self.base() - self.base_used);
        let mut left = amount - base;
        let mut debits = vec![];
        for (&k, g) in &self.generation {
            if left == 0 {
                break;
            }
            let take = u128::from(left).min(g.available) as u64;
            if take > 0 {
                debits.push((k, take));
                left -= take;
            }
        }
        if left != 0 {
            return Err(InvalidMarket);
        }
        self.reserved.add(self.ms as i64, amount, self.profile)?;
        for (i, take) in &debits {
            let g = self.generation.get_mut(i).expect("planned on this generation");
            g.available -= u128::from(*take);
            g.consumed += u128::from(*take);
        }
        self.consumed += u128::from(amount - base);
        self.base_used += base;
        self.extra_used += amount - base;
        self.outstanding += amount;
        self.works.insert(source.work);
        self.tickets.insert(source.ticket);
        self.obligations.insert(
            source.id,
            Obligation { source, deadline: deadline_ms, amount, period: self.ms / TICK, base, debits, status: Status::Pending },
        );
        Ok(allocation)
    }

    pub fn issue(&mut self, source: Source) -> Result<u64, Refusal> {
        let row = self.obligations.get_mut(&source.id).ok_or(OutsideQuote)?;
        if row.source != source || row.status != Status::Pending || self.ms > row.deadline {
            return Err(OutsideQuote);
        }
        self.issued.add(self.ms as i64, row.amount, self.profile)?;
        self.outstanding -= row.amount;
        self.total_issued += row.amount;
        row.status = Status::Issued;
        Ok(row.amount)
    }

    pub fn forfeit_expired(&mut self, source: Source) -> Result<(), Refusal> {
        let row = self.obligations.get_mut(&source.id).ok_or(OutsideQuote)?;
        if row.source != source || row.status != Status::Pending || self.ms <= row.deadline {
            return Err(OutsideQuote);
        }
        self.outstanding -= row.amount;
        row.status = Status::Forfeited;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod risks;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn new() -> Ledger {
        Ledger::genesis(Profile { base_7_days: 7_000_000 * 100_000_000, supply_limit: u64::MAX, max_records: 100_000 }).unwrap()
    }
    fn id(n: u64) -> BurnId {
        BurnId { transaction: h(n), leg: 0 }
    }
    fn source(n: u64) -> Source {
        Source { id: h(n), ticket: h(n + 1), work: h(n + 2), recipient: h(99) }
    }
    #[test]
    fn split_invariance_expiry_and_skipped_ticks() {
        let mut l = new();
        for i in 1..=5 {
            l.credit_burn(id(i), 1).unwrap()
        }
        assert_eq!(l.credit(), (4, 0, 0, 0));
        let before = l.clone();
        assert!(l.credit_burn(id(1), 1).is_err());
        assert_eq!(l, before);
        l.advance(TICK - 1).unwrap();
        assert_eq!(l.extra(), 0);
        let mut paid = 0;
        for n in 1..=HORIZON {
            l.advance(n * TICK).unwrap();
            paid += l.extra();
        }
        assert_eq!(paid, 4);
        l.advance(TICK * (HORIZON + 1)).unwrap();
        assert_eq!(l.credit(), (4, 0, 4, 0));
        let mut skip = before;
        skip.advance(TICK * (HORIZON + 1)).unwrap();
        assert_eq!(skip, l);
    }
    #[test]
    fn original_obligation_survives_credit_expiry_and_never_issues_twice() {
        let mut l = new();
        l.credit_burn(id(1), u64::MAX).unwrap();
        l.advance(TICK).unwrap();
        let amount = 5 * l.base();
        assert_eq!(l.available(), amount);
        let work = source(10);
        let weights = [(h(5), 1)];
        let original = borsh::to_vec(&l).unwrap();
        l.reserve(work, amount, amount, WINDOW, &weights).unwrap();
        let bytes = borsh::to_vec(&l).unwrap();
        assert_eq!(l.available(), 0);
        assert!(l.reserve(work, amount, amount, WINDOW, &weights).is_err());
        let mut reorg: Ledger = borsh::from_slice(&original).unwrap();
        reorg.reserve(work, amount, amount, WINDOW, &weights).unwrap();
        assert_eq!(borsh::to_vec(&reorg).unwrap(), bytes);
        let mut restored: Ledger = borsh::from_slice(&bytes).unwrap();
        restored.advance(TICK * (HORIZON + 1)).unwrap();
        assert_eq!(restored.generated, restored.consumed + restored.expired);
        assert_eq!(restored.balances(), (amount, 0));
        assert!(restored.issue(Source { recipient: h(100), ..work }).is_err());
        assert_eq!(restored.issue(work).unwrap(), amount);
        assert!(restored.issue(work).is_err());
        assert_eq!(restored.balances(), (0, amount));
        assert!(restored.reserve(Source { id: h(6), ..work }, 1, 1, WINDOW, &weights).is_err());
    }
    #[test]
    fn seven_day_cap_preserves_tick_rate_and_checks_overflow() {
        let p = new().profile;
        assert_eq!(WINDOW, 604_800_000);
        assert_eq!(WINDOW_TICKS, 5_040);
        assert_eq!(HORIZON * TICK, 86_400_000);
        assert_eq!(p.window_cap().unwrap(), 35_000_000 * 100_000_000);
        let odd = Profile { base_7_days: WINDOW_TICKS + 7, ..p };
        assert_eq!(odd.window_cap().unwrap(), 25_235);
        assert_eq!(Profile { base_7_days: u64::MAX, ..p }.window_cap(), Err(Overflow));
        let mut l = new();
        let mut weekly_base = 0;
        for k in 0..WINDOW_TICKS {
            l.advance(k * TICK).unwrap();
            weekly_base += l.base();
        }
        assert_eq!(weekly_base, 7_000_000 * 100_000_000);
    }

    #[test]
    fn exact_open_left_window_and_distinct_reservation_and_issue_clocks() {
        let p = new().profile;
        let mut w = Window::default();
        w.add(-1, p.window_cap().unwrap() - 1, p).unwrap();
        w.add(0, 1, p).unwrap();
        w.advance(WINDOW as i64 - 2);
        assert!(w.add(WINDOW as i64 - 2, 1, p).is_err());
        w.advance(WINDOW as i64 - 1);
        assert_eq!(w.total(), 1);
        w.advance(WINDOW as i64);
        assert_eq!(w.total(), 0);
        let mut l = new();
        l.advance(TICK - 1).unwrap();
        let amount = l.base();
        l.reserve(source(3), amount, amount, WINDOW, &[(h(5), 1)]).unwrap();
        l.advance(TICK).unwrap();
        l.issue(source(3)).unwrap();
        l.advance(WINDOW + TICK - 1).unwrap();
        assert_eq!(l.windows(), (0, amount));
        l.advance(WINDOW + TICK).unwrap();
        assert_eq!(l.windows(), (0, 0));
        let mut l = new();
        let mut sum = 0;
        for i in 0..WINDOW_TICKS {
            l.advance(i * TICK).unwrap();
            sum += l.base();
        }
        assert_eq!(sum, p.base_7_days);
    }
    #[test]
    fn concurrent_boundaries_credit_next_period_and_forfeit_without_revival() {
        use super::super::{MarketAmounts, auction::*, trade::Creator};
        let mut b = Book::open(h(2), 0, Rules { lot_atoms: 1, max_tick: 120, max_orders: 8, max_lots: 7 }).unwrap();
        for (i, side) in [(1, Side::Buy), (2, Side::Sell)] {
            b.admit(
                PERIOD_MS - 1,
                h(i),
                Limit { owner: h(i), side, lots: 1, tick: 100, expires_ms: PERIOD_MS, max_fee: 1000 },
                Creator::Registered,
            )
            .unwrap();
        }
        let mut pool = MarketAmounts::at_registration();
        pool.inventory -= 1;
        pool.holders = 1;
        let out = b.clear(PERIOD_MS, pool, Creator::Registered, |_| true).unwrap();
        assert_eq!(out.burn, 975);
        let mut l = new();
        l.advance(PERIOD_MS).unwrap();
        for (amount, f, m) in [(975, true, false), (975, false, true), (976, true, true)] {
            assert!(l.record_settled(id(7), &out, amount, f, m).is_err());
        }
        l.record_settled(id(7), &out, 975, true, true).unwrap();
        assert!(l.record_settled(id(7), &out, 975, true, true).is_err());
        assert_eq!(l.credit(), (780, 0, 0, 0));
        assert_eq!(l.extra(), 0);
        l.advance(PERIOD_MS + TICK).unwrap();
        assert_eq!(l.extra(), 1);
        let amount = l.available();
        l.reserve(source(9), amount, amount, l.ms, &[(h(2), 1)]).unwrap();
        l.advance(l.ms + 1).unwrap();
        assert!(l.issue(source(9)).is_err());
        l.forfeit_expired(source(9)).unwrap();
        assert!(l.forfeit_expired(source(9)).is_err());
        assert_eq!(l.available(), 0);
        assert_eq!(l.balances(), (0, 0));
        assert_eq!(l.credit(), (780, 1, 0, 0));
    }
}

#[cfg(test)]
#[test]
fn consensus_clock_contracts_are_independent() {
    use crate::{palw_fast_final600 as palw, palw_heartbeat_v1 as hb};
    assert_eq!(palw::EXECUTION_CYCLE_MS, 600_000);
    assert_eq!(palw::MEAN_NATURAL_WIN_INTERVAL_MS, 600_000);
    assert_eq!(hb::HEARTBEAT_RECOVERY_INTERVAL_MS, 120_000);
    assert_eq!(palw::PUBLIC_REFUTATION_WINDOW_MS, 6 * 3_600_000);
    assert_eq!(super::auction::listing::SWITCH_MS, 10 * 3_600_000);
    assert_eq!(HORIZON * TICK, 24 * 3_600_000);
    assert_eq!(WINDOW, 7 * 24 * 3_600_000);
}
