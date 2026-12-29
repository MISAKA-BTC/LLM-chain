//! Compact monetary state for the isolated simultaneous reservation/issue
//! contract. Long-lived identities belong to the native award and clearing
//! tables. The native prefix index supplies the exact window at each call.
use super::*;
use crate::palw_native_resource_v1::wire::wire_struct;

#[derive(Clone, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(crate) struct Snapshot {
    pub ms: u64,
    pub issued: u64,
    pub base_used: u64,
    pub extra_used: u64,
    pub generated: u128,
    pub consumed: u128,
    pub expired: u128,
    pub carry: u8,
    // Generation, total credit, cumulative consumption and remaining current slice.
    pub generations: Vec<(u64, u128, u128, u128)>,
}
wire_struct!(Snapshot;u64,u64,u64,u64,u128,u128,u128,u8,Vec<(u64,u128,u128,u128)>);

impl Snapshot {
    /// Validate before arithmetic in advance(). This reconstructs only the
    /// current generation set, even if a checkpoint spans many years.
    pub(crate) fn open(&self, profile: Profile, now: u64, window: u64) -> Result<Ledger, Refusal> {
        let mut l = Ledger::genesis(profile)?;
        if self.ms > now
            || self.carry >= 5
            || self.issued > profile.supply_limit
            || window > self.issued
            || window > profile.window_cap()?
            || self.generations.len() > (HORIZON + 1) as usize
        {
            return Err(InvalidMarket);
        }
        // This checkpoint has no deferred reservations. Every consumed credit
        // and every base atom must be backed by distinct issued atoms. Earlier
        // ticks had their own base, even after their generations aged out.
        let base_total = u128::from(self.issued).checked_sub(self.consumed).ok_or(InvalidMarket)?;
        let prior_base = base_total.checked_sub(u128::from(self.base_used)).ok_or(InvalidMarket)?;
        let prior_extra = self.consumed.checked_sub(u128::from(self.extra_used)).ok_or(InvalidMarket)?;
        if prior_extra > 4 * prior_base || (prior_extra != 0 && prior_base < u128::from(profile.base_7_days / WINDOW_TICKS)) {
            return Err(InvalidMarket);
        }
        l.ms = self.ms;
        l.base_used = self.base_used;
        l.extra_used = self.extra_used;
        l.total_issued = self.issued;
        l.generated = self.generated;
        l.consumed = self.consumed;
        l.expired = self.expired;
        l.remainder = self.carry;
        let mut previous = None;
        let mut older_slice_left = false;
        let (mut remaining, mut consumed, mut expired, mut due, mut used) = (0u128, 0u128, 0u128, 0u128, 0u128);
        for &(i, amount, spent, available) in &self.generations {
            let age = (self.ms / TICK).checked_sub(i).ok_or(InvalidMarket)?;
            if age > HORIZON || previous.is_some_and(|prior| prior >= i) {
                return Err(InvalidMarket);
            }
            previous = Some(i);
            let released = cumulative(amount, age, HORIZON);
            let slice = released - cumulative(amount, age.saturating_sub(1), HORIZON);
            let active = slice.checked_sub(available).ok_or(InvalidMarket)?;
            let lost = released.checked_sub(spent).and_then(|x| x.checked_sub(available)).ok_or(InvalidMarket)?;
            // reserve() consumes this tick's slices oldest first. Future
            // allocations and expired amounts do not block a newer slice.
            if active > spent || (active > 0 && older_slice_left) {
                return Err(InvalidMarket);
            }
            older_slice_left |= available > 0;
            remaining = remaining.checked_add(amount - released + available).ok_or(Overflow)?;
            consumed = consumed.checked_add(spent).ok_or(Overflow)?;
            expired = expired.checked_add(lost).ok_or(Overflow)?;
            due = due.checked_add(slice).ok_or(Overflow)?;
            used = used.checked_add(active).ok_or(Overflow)?;
            l.generation.insert(i, Generation { amount, consumed: spent, expired: lost, available });
        }
        l.extra_budget = due.min(4 * u128::from(l.base())) as u64;
        if used != u128::from(l.extra_used)
            || l.extra_used > l.extra_budget
            || l.base_used > l.base()
            || (l.extra_used != 0 && l.base_used != l.base())
            || consumed > l.consumed
            || expired > l.expired
            || l.generated.checked_sub(l.consumed).and_then(|v| v.checked_sub(l.expired)) != Some(remaining)
        {
            return Err(InvalidMarket);
        }
        l.advance(now)?;
        // This is a single-clock working ledger. Never persist a made-up
        // timestamp for this opening balance or advance it to another clock.
        l.reserved.total = window;
        l.issued.total = window;
        Ok(l)
    }
}

impl Ledger {
    pub(crate) fn checkpoint(&self) -> Result<Snapshot, Refusal> {
        if self.outstanding != 0 || self.issued != self.reserved || self.obligations.values().any(|r| r.status != Status::Issued) {
            return Err(InvalidMarket);
        }
        Ok(Snapshot {
            ms: self.ms,
            issued: self.total_issued,
            base_used: self.base_used,
            extra_used: self.extra_used,
            generated: self.generated,
            consumed: self.consumed,
            expired: self.expired,
            carry: self.remainder,
            generations: self.generation.iter().map(|(&k, g)| (k, g.amount, g.consumed, g.available)).collect(),
        })
    }

    pub(crate) fn issued_split(&self, id: Hash64) -> Result<(u64, Vec<(u64, u64)>), Refusal> {
        let row = self.obligations.get(&id).ok_or(InvalidMarket)?;
        if row.status != Status::Issued {
            return Err(InvalidMarket);
        }
        Ok((row.base, row.debits.clone()))
    }
}

/// Immutable public view. A caller cannot advance a partially materialized
/// timestamp index outside the authenticated selected-state transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    base: u64,
    extra: u64,
    available: u64,
    credit: (u128, u128, u128, u8),
    balances: (u64, u64),
    windows: (u64, u64),
}

impl From<&Ledger> for View {
    fn from(l: &Ledger) -> Self {
        Self {
            base: l.base(),
            extra: l.extra(),
            available: l.available(),
            credit: l.credit(),
            balances: l.balances(),
            windows: l.windows(),
        }
    }
}
impl View {
    /// Rolling checkpoints contain post-cut simultaneous reservations only.
    /// Combine both exact legacy windows when quoting an immediately issued award.
    pub(crate) fn with_predecessor(
        mut self,
        profile: Profile,
        outstanding: u64,
        issued: u64,
        reserved_window: u64,
        issued_window: u64,
    ) -> Result<Self, Refusal> {
        let cap = profile.window_cap()?;
        self.balances.0 = self.balances.0.checked_add(outstanding).ok_or(Overflow)?;
        self.balances.1 = self.balances.1.checked_add(issued).ok_or(Overflow)?;
        self.windows.0 = self.windows.0.checked_add(reserved_window).ok_or(Overflow)?;
        self.windows.1 = self.windows.1.checked_add(issued_window).ok_or(Overflow)?;
        let supply =
            profile.supply_limit.checked_sub(self.balances.0).and_then(|x| x.checked_sub(self.balances.1)).ok_or(OutsideQuote)?;
        let window = cap.checked_sub(self.windows.0.max(self.windows.1)).ok_or(OutsideQuote)?;
        self.available = self.available.min(supply).min(window);
        Ok(self)
    }
    pub fn base(self) -> u64 {
        self.base
    }
    pub fn extra(self) -> u64 {
        self.extra
    }
    pub fn available(self) -> u64 {
        self.available
    }
    pub fn credit(self) -> (u128, u128, u128, u8) {
        self.credit
    }
    pub fn balances(self) -> (u64, u64) {
        self.balances
    }
    pub fn windows(self) -> (u64, u64) {
        self.windows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_weeks_of_slices_match_full_history_after_every_reopen() {
        let profile = Profile { base_7_days: 10 * WINDOW_TICKS + 7, supply_limit: u64::MAX, max_records: 100_000 };
        let mut history = Ledger::genesis(profile).unwrap();
        let mut state = Snapshot::default();
        let id = Hash64::from_u64_word;
        for k in 0..=2 * WINDOW_TICKS {
            let t = TICK * k + 7;
            history.advance(t).unwrap();
            let mut compact = state.open(profile, t, history.windows().1).unwrap();
            assert_eq!(View::from(&compact), View::from(&history));
            if k % 179 == 0 {
                for l in [&mut history, &mut compact] {
                    l.credit_burn(BurnId { transaction: id(k), leg: 0 }, 12347).unwrap();
                }
            }
            if k % 7 != 0 && history.available() > 0 {
                let source = Source { id: id(k), work: id(k + 1), ticket: id(k + 2), recipient: id(42) };
                let amount = history.available();
                assert!(amount <= 5 * history.base());
                for l in [&mut history, &mut compact] {
                    l.reserve(source, amount, amount, t, &[(id(22), 1)]).unwrap();
                    l.issue(source).unwrap();
                }
                assert_eq!(history.issued_split(source.id), compact.issued_split(source.id));
            }
            state = compact.checkpoint().unwrap();
            assert_eq!(history.checkpoint().unwrap(), state);
            assert_eq!(View::from(&compact), View::from(&history));
        }
        let mut broken = state.clone();
        broken.generations[0].3 += 1;
        assert!(broken.open(profile, state.ms, 0).is_err());
        assert!(state.open(profile, state.ms - 1, 0).is_err());
        let jumped = state.open(profile, state.ms + WINDOW, 0).unwrap();
        history.advance(state.ms + WINDOW).unwrap();
        assert_eq!(View::from(&history), View::from(&jumped));
        assert!(jumped.checkpoint().unwrap().generations.is_empty());
        assert_eq!(jumped.generated, jumped.expired + jumped.consumed);
    }

    #[test]
    fn mdc24_checkpoint_cannot_reuse_current_base_for_an_earlier_tick() {
        let profile = Profile { base_7_days: WINDOW_TICKS * 10, supply_limit: u64::MAX, max_records: 1000 };
        // The first slice was used at tick 1. Tick 2 has used only its base.
        let mut s = Snapshot {
            ms: 2 * TICK,
            issued: 21,
            base_used: 10,
            generated: 720,
            consumed: 1,
            generations: vec![(0, 720, 1, 1)],
            ..Default::default()
        };
        assert!(s.open(profile, s.ms, 21).is_ok());
        for issued in [10, 11, 20] {
            s.issued = issued;
            assert!(s.open(profile, s.ms, issued).is_err());
        }
        s.consumed = u128::MAX;
        assert!(s.open(profile, s.ms, 0).is_err());
    }

    #[test]
    fn mdc24_checkpoint_rejects_skipped_older_slice_with_equal_totals() {
        let profile = Profile { base_7_days: WINDOW_TICKS * 10, supply_limit: u64::MAX, max_records: 1000 };
        // One expired unit at tick 1. At tick 2 each generation supplies one.
        let mut s = Snapshot {
            ms: 2 * TICK,
            issued: 11,
            base_used: 10,
            extra_used: 1,
            generated: 1440,
            consumed: 1,
            expired: 1,
            generations: vec![(0, 720, 1, 0), (1, 720, 0, 1)],
            ..Default::default()
        };
        assert!(s.open(profile, s.ms, 11).is_ok());
        s.generations = vec![(0, 720, 0, 1), (1, 720, 1, 0)];
        assert!(s.open(profile, s.ms, 11).is_err());
        assert!(s.open(profile, s.ms + WINDOW, 0).is_err());
    }

    #[test]
    fn maximum_generation_count_and_corrupt_checkpoint() {
        let profile = Profile { base_7_days: WINDOW_TICKS * 10, supply_limit: u64::MAX, max_records: 1000 };
        let mut l = Ledger::genesis(profile).unwrap();
        for i in 0..=HORIZON {
            l.advance(i * TICK).unwrap();
            l.credit_burn(BurnId { transaction: Hash64::from_u64_word(i), leg: 0 }, 900).unwrap();
        }
        let mut s = l.checkpoint().unwrap();
        assert_eq!(s.generations.len(), 721);
        assert_eq!(s.open(profile, s.ms, 0).unwrap().available(), 50);
        assert_eq!(s.open(profile, s.ms + TICK, 0).unwrap().checkpoint().unwrap().generations.len(), 720);
        s.generations.push((0, 0, 0, 0));
        assert!(s.open(profile, s.ms, 0).is_err());
    }
}
