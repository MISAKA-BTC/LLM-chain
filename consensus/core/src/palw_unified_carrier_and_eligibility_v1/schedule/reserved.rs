//! RFC-0014 reserved-control-slots. The mask remains part of the original
//! policy. This view is scoped to one authenticated selected parent.
use super::{Hash64, SchedulePolicy};
use crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1 as MS;
use crate::{palw_tb1::carriage::Rules, palw_tx_profile::TxProfile};
use std::{collections::BTreeMap, io};

#[cfg(test)]
mod tests;

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid reserved control calendar")
}

/// The existing TB1 selected-position checkpoint stores bounded absolute
/// reservations, never a repeating mask. Offset 0 denotes S-28 seconds.
/// Empty entries can only occur at the end of the fixed-size checkpoint.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Booking {
    pub owner: Hash64,
    pub start: u64,
    pub bits: u64,
}

crate::palw_native_resource_v1::native_struct!(Booking; owner, start, bits);

impl Booking {
    pub fn slots(self) -> io::Result<Vec<u64>> {
        if self.start < 600 || self.start % 600 != 0 || self.owner == Hash64::default() || self.bits == 0 {
            return Err(bad());
        }
        let mut slots = Vec::new();
        for n in 0..64 {
            if self.bits & (1u64 << n) == 0 {
                continue;
            }
            let offset = 8 * n;
            // S-28..-4, S+4..+28, S+244..+268.
            if !matches!(offset, 0..=56 | 272..=296) {
                return Err(bad());
            }
            slots.push((self.start - 28).checked_add(offset).ok_or_else(bad)?);
        }
        Ok(slots)
    }
}

#[derive(Clone, Debug)]
pub struct Effective<'a> {
    policy: &'a SchedulePolicy,
    added: BTreeMap<u64, Hash64>,
}

impl<'a> Effective<'a> {
    pub(super) fn base(policy: &'a SchedulePolicy) -> Self {
        Self { policy, added: BTreeMap::new() }
    }
    pub(crate) fn selected(policy: &'a SchedulePolicy, rows: &[Booking]) -> io::Result<Self> {
        let mut result = Self::base(policy);
        for (i, row) in rows.iter().enumerate() {
            if rows[..i].iter().any(|r| r.owner == row.owner || r.start >= row.start) {
                return Err(bad());
            }
            if policy.exec_slot_mask != TxProfile::MARKET_1_EXEC_MASK {
                return Err(bad());
            }
            for s in row.slots()? {
                if result.added.insert(s, row.owner).is_some() {
                    return Err(bad());
                }
            }
        }
        Ok(result)
    }
    pub fn owner(&self, s: u64) -> Option<Hash64> {
        self.added.get(&s).copied()
    }
    pub fn exec_slot(&self, s: u64) -> bool {
        self.policy.exec_slot(s) && !self.added.contains_key(&s)
    }
    pub fn control_slot(&self, elapsed: u64) -> Option<u64> {
        let current = elapsed / MS;
        (current.saturating_sub(self.policy.permit_lifetime_slots.min(63))..=current).rev().find(|&s| !self.exec_slot(s))
    }
    pub fn next_control_timestamp(&self, slot: u64) -> Option<u64> {
        let next = (1..=64).filter_map(|n| slot.checked_add(n)).find(|&s| !self.exec_slot(s))?;
        let exec = (1..=64).filter_map(|n| next.checked_add(n)).find(|&s| self.exec_slot(s))?;
        self.policy.rate_clock.origin_ms().checked_add(exec.checked_mul(MS)?)
    }
    pub fn signing_rounds(&self, genesis: u64, anchor: u64, accepting: u64, closed: Option<u64>) -> Option<Vec<u64>> {
        let end = self.control_slot(accepting)?.checked_sub(1)?;
        let lifetime = self.policy.permit_lifetime_slots;
        let first = closed?
            .checked_add(1)?
            .max((anchor / MS).saturating_sub(63))
            .max((accepting / MS).saturating_sub(lifetime))
            .max((anchor / MS).saturating_sub(lifetime));
        let mut rounds = vec![];
        for s in first..=(anchor / MS).min(end) {
            if !self.exec_slot(s) {
                continue;
            }
            let start = self.policy.rate_clock.origin_ms().checked_add(s.checked_mul(MS)?)?;
            let round = start.saturating_sub(genesis).div_ceil(MS);
            if self.policy.exec_round_slot(genesis, round) == Some(s) {
                rounds.push(round);
            }
        }
        Some(rounds)
    }
    /// Re-evaluate every prefix and every reverse deletion on the same
    /// unmodified parent. No tentative assignment escapes a failed trial.
    pub fn reserve(
        &self,
        owner: Hash64,
        elapsed: u64,
        windows: &[(u64, u64)],
        protected: &[(u64, u64)],
        mut fits: impl FnMut(&Self) -> io::Result<bool>,
    ) -> io::Result<Vec<u64>> {
        if self.policy.exec_slot_mask != TxProfile::MARKET_1_EXEC_MASK
            || owner == Hash64::default()
            || windows.len() > self.policy.max_reservation_changes as usize
        {
            return Err(bad());
        }
        if fits(self)? {
            return Ok(vec![]);
        }
        let lead = (elapsed / MS).checked_add(self.policy.publication_lead_slots).ok_or_else(bad)?;
        let mut trial = self.clone();
        let mut selected = Vec::new();
        let mut scanned = 0u64;
        for &(lo, hi) in windows {
            if lo > hi {
                return Err(bad());
            }
            let first = lo.div_ceil(MS);
            let first = first.checked_add((4 + 8 - first % 8) % 8).ok_or_else(bad)?;
            for s in (first..=hi / MS).step_by(8) {
                scanned = scanned.checked_add(1).ok_or_else(bad)?;
                if scanned > self.policy.max_schedule_slots {
                    return Err(bad());
                }
                // The previous ordinary control is the first turn whose
                // successor timestamp changes. Protect signed market spans,
                // including the preceding control and first merge turn.
                if s - 4 <= lead || !trial.exec_slot(s) || protected.iter().any(|&(a, b)| s - 4 < b && s.saturating_add(8) >= a) {
                    continue;
                }
                if selected.len() >= self.policy.max_reservation_changes as usize {
                    return Err(bad());
                }
                selected.push(s);
                trial.added.insert(s, owner);
                if !fits(&trial)? {
                    continue;
                }
                for &k in selected.iter().rev() {
                    trial.added.remove(&k);
                    if !fits(&trial)? {
                        trial.added.insert(k, owner);
                    }
                }
                selected.retain(|s| trial.owner(*s) == Some(owner));
                return Ok(selected);
            }
        }
        Err(io::Error::new(io::ErrorKind::WouldBlock, "no conflict-free control sequence before original deadline"))
    }
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub slot: u64,
    pub seat: u8,
    pub stamp: u64,
    pub complete: u64,
    pub control: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct Duty<'a> {
    pub rules: &'a Rules,
    pub first: u64,
    pub end: u64,
    pub active: u8,
}

impl Effective<'_> {
    /// Parent RateClock and proposal time are different coordinates. The
    /// next proposal may only use a later physical slot assigned to a live
    /// seat. The failed send consumes time but does not move the parent.
    pub fn route(
        &self,
        duty: Duty<'_>,
        from: u64,
        through: u64,
        count: usize,
        offline: Option<u8>,
        retry: Option<usize>,
    ) -> io::Result<Vec<Turn>> {
        let r = duty.rules;
        r.validate()?;
        let origin = self.policy.rate_clock.origin_ms();
        if duty.active & !15 != 0
            || from > through
            || from < origin
            || duty.first >= duty.end
            || duty.end > r.slot_limit
            || count == 0
            || count > self.policy.max_schedule_slots as usize
            || offline.is_some_and(|s| s >= 4)
            || retry.is_some_and(|i| i >= count)
        {
            return Err(bad());
        }
        let live = duty.active & !offline.map_or(0, |s| 1u8 << s);
        if (live & 15).count_ones() < u32::from(r.quorum) {
            return Ok(vec![]);
        }
        let mut result = Vec::new();
        let mut parent = from;
        let mut ready = from;
        let mut earliest = duty.first;
        let mut failed = false;
        while result.len() < count {
            let Some(control) = self.control_slot(parent - origin) else { break };
            let floor = self.next_control_timestamp(control).ok_or_else(bad)?.max(ready);
            let mut k = earliest.max(floor.saturating_sub(r.origin_ms) / r.interval_ms);
            let mut sent = false;
            while k < duty.end {
                let seat = r.seat(duty.first, k)?;
                let window = r.proposal_window(k)?;
                let stamp = floor.max(window.start);
                if stamp > through {
                    break;
                }
                if live & (1 << seat) != 0 && stamp < window.end {
                    let complete = stamp.checked_add(r.processing_ms()?).and_then(|t| t.checked_add(r.max_skew_ms)).ok_or_else(bad)?;
                    if complete > through {
                        break;
                    }
                    ready = complete;
                    earliest = k + 1;
                    if !failed && retry == Some(result.len()) {
                        failed = true;
                    } else {
                        result.push(Turn { slot: k, seat, stamp, complete, control });
                        parent = parent.max(stamp);
                    }
                    sent = true;
                    break;
                }
                k += 1;
            }
            if !sent {
                break;
            }
        }
        Ok(result)
    }
}

impl Effective<'_> {
    /// Time feasibility only. Existing stage admission validates the paid
    /// envelopes, dependencies and actual release evidence separately.
    #[cfg(test)]
    fn job_booking(
        &self,
        owner: Hash64,
        duty: Duty<'_>,
        elapsed: u64,
        s: u64,
        protected: &[(u64, u64)],
    ) -> io::Result<Option<Booking>> {
        self.job_booking_before(owner, duty, elapsed, s, protected, u64::MAX)
    }
    pub fn job_booking_before(
        &self,
        owner: Hash64,
        duty: Duty<'_>,
        elapsed: u64,
        s: u64,
        protected: &[(u64, u64)],
        until_exclusive: u64,
    ) -> io::Result<Option<Booking>> {
        let origin = self.policy.rate_clock.origin_ms();
        if !duty.rules.reserved_control() {
            return Err(bad());
        }
        let phases = job_phases(elapsed, s, until_exclusive)?;
        origin.checked_add(s).and_then(|t| t.checked_add(crate::palw_fast_final600::FINAL_WINDOW_MS[1])).ok_or_else(bad)?;
        let windows = [1, 2, 4].map(|i| (phases[i].1, phases[i].2));
        let mut failure = None;
        let owner_start = s / MS;
        // No new applicant can use an earlier Job's turns, even if
        // it would otherwise fit without making a new reservation.
        if self.added.iter().any(|(&slot, &id)| id == owner || (owner_start - 28..=owner_start + 268).contains(&slot)) {
            return Err(bad());
        }
        let result = self.reserve(owner, elapsed, &windows, protected, |trial| {
            for (label, lo, hi, count) in phases {
                for stopped in [None, Some(0), Some(1), Some(2), Some(3)] {
                    for retry in std::iter::once(None).chain((0..count).map(Some)) {
                        let turns = trial.route(duty, origin + lo, origin + hi, count, stopped, retry)?;
                        if turns.len() != count {
                            failure = Some(format!(
                                "{} stopped={stopped:?} retry={retry:?} until={} need={count} available={} last={:?}",
                                label,
                                origin + hi,
                                turns.len(),
                                turns.last().map(|t| (t.seat, t.complete))
                            ));
                            return Ok(false);
                        }
                    }
                }
            }
            Ok(true)
        });
        let slots = result.map_err(|e| match (e.kind(), failure) {
            (io::ErrorKind::WouldBlock, Some(why)) => io::Error::new(io::ErrorKind::WouldBlock, why),
            _ => e,
        })?;
        if slots.is_empty() {
            return Ok(None);
        }
        let mut booking = Booking { owner, start: owner_start, bits: 0 };
        for s in slots {
            booking.bits |= 1u64.checked_shl(((s - (owner_start - 28)) / 8) as u32).ok_or_else(bad)?;
        }
        booking.slots()?;
        Ok(Some(booking))
    }
}

/// The same phase bounds feed admission and the read-only Genesis screen.
/// The first phase starts at the actual parent, never an implied slot grant.
pub(crate) fn job_phases(elapsed: u64, s: u64, until_exclusive: u64) -> io::Result<[(&'static str, u64, u64, usize); 7]> {
    use crate::palw_fast_final600::{
        EXEC_RELEASE_END_MS, EXECUTION_CYCLE_MS, FINAL_WINDOW_MS, G14_READY_END_MS, G14_REEXECUTION_BUDGET_MS, ORIGINAL_WINDOW_MS,
        PANEL_READY_END_MS, cycle::CycleLeaseV1,
    };
    let cut = s.checked_sub(CycleLeaseV1::RESIDENT_CLOSE_LEAD_MS).ok_or_else(bad)?;
    if s % EXECUTION_CYCLE_MS != 0 || elapsed >= cut || s == 0 {
        return Err(bad());
    }
    let end = s.checked_add(PANEL_READY_END_MS).ok_or_else(bad)?;
    let finish = s.checked_add(FINAL_WINDOW_MS[1]).ok_or_else(bad)?;
    let last = finish.min(until_exclusive.checked_sub(1).ok_or_else(bad)?);
    if last < s + FINAL_WINDOW_MS[0] {
        return Err(bad());
    }
    // Only freeze, EXEC and PANEL publication may borrow market slots.
    // Other edges are checked under the same clock, never granted
    // an extra mid-point. These are timing constraints, not originals.
    Ok([
        ("Job and acceptance", elapsed, cut - 1, 2),
        ("queue cut, EXEC freeze and Short", cut, s - 1, 4),
        ("EXEC publication", s, s + EXEC_RELEASE_END_MS, 5),
        ("Original, debit and PANEL Short", s + ORIGINAL_WINDOW_MS[0], s + ORIGINAL_WINDOW_MS[1], 3),
        ("PANEL publication", s + ORIGINAL_WINDOW_MS[1], end, 5),
        ("review and acceptance", end + G14_REEXECUTION_BUDGET_MS, s + G14_READY_END_MS, 3),
        ("Final and acceptance", s + FINAL_WINDOW_MS[0], last, 2),
    ])
}

impl std::ops::Deref for Effective<'_> {
    type Target = SchedulePolicy;
    fn deref(&self) -> &Self::Target {
        self.policy
    }
}
