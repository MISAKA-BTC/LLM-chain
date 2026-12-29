//! One admission calculation for a proposed EXEC batch, native selection
//! and restored active reservations. Preserve the limits of earlier owners.
use super::*;
use court::{Booking, Calendar};

/// The authenticated copy of a carried reservation is immutable. Repeated
/// references within a contract are counted once, not once per stage.
#[derive(Default)]
struct Active {
    calendars: Vec<Calendar>,
    reserved: BTreeMap<Hash64, Booking>,
}
impl Active {
    fn load(route: &Route) -> io::Result<Self> {
        let mut result = Self::default();
        for (id, _) in rows(route, ACTIVE) {
            let (_, contract) = registration(route, id)?;
            result.add(contract.calendar, contract.reservations)?;
        }
        Ok(result)
    }

    fn add(&mut self, calendar: Calendar, rows: Vec<Booking>) -> io::Result<()> {
        // A second EXEC cannot claim a booking owned by another one,
        // even if every signed amount happens to match.
        if rows.iter().any(|v| self.reserved.contains_key(&v.id)) {
            return Err(invalid());
        }
        calendar.check(&rows)?;
        if !self.calendars.contains(&calendar) {
            self.calendars.push(calendar);
        }
        for v in rows {
            self.reserved.insert(v.id, v);
        }
        Ok(())
    }

    fn check(&self, extra: &[&Booking]) -> io::Result<()> {
        for calendar in &self.calendars {
            calendar.check_overlap(self.reserved.values().chain(extra.iter().copied()))?;
        }
        Ok(())
    }

    fn incoming(&self, pending: &[Booking], calendar: &Calendar, new: &[Booking]) -> io::Result<()> {
        if pending.iter().chain(new).any(|v| self.reserved.contains_key(&v.id))
            || new.iter().any(|v| pending.iter().any(|p| p.id == v.id))
        {
            return Err(invalid());
        }
        let batch = pending.iter().chain(new);
        calendar.check(batch.clone())?;
        calendar.check_overlap(self.reserved.values().chain(batch.clone()))?;
        self.check(&batch.collect::<Vec<_>>())
    }
}

pub(super) fn check_live(route: &Route) -> io::Result<()> {
    let bookings = docket::active_bookings(route)?;
    Active::load(route)?.check(&bookings.iter().collect::<Vec<_>>())
}

pub(super) fn check_incoming(route: &Route, pending: &[Booking], contract: &Contract) -> io::Result<()> {
    if contract.sources.iter().any(|s| route.aux.contains_key(&(TABLE, key(SOURCE, s.id)))) {
        return Err(invalid());
    }
    let mut active = Active::load(route)?;
    for b in docket::active_bookings(route)? {
        if active.reserved.insert(b.id, b).is_some() {
            return Err(invalid());
        }
    }
    active.incoming(pending, &contract.calendar, &contract.reservations)
}

impl State {
    pub(crate) fn check_gc2_court_capacity_v3(&self, pending: &[Booking], contract: &Contract) -> io::Result<()> {
        check_incoming(self.kernel_route.as_ref().ok_or_else(invalid)?, pending, contract)
    }
}

/// Only the signed booking is projected. No DAA conversion or spend is
/// inferred from a grant, a claimant's observation, or an old QF1 prefix.
pub(super) fn check_upload(
    route: &Route,
    book: &court::upload::Book,
    carried: &[Booking],
    candidate: Option<(&Booking, court::Position)>,
) -> io::Result<()> {
    let active = Active::load(route)?;
    if book.entries.iter().any(|(id, e)| !book.releases.contains_key(id) && active.reserved.contains_key(&e.start.booked.id)) {
        return Err(invalid());
    }
    let mut rows: Vec<_> = active.reserved.into_values().collect();
    rows.extend_from_slice(carried);
    for earlier in &active.calendars {
        book.check_capacity(earlier, &rows, candidate, true)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn booking(id: u64, start: u64, end: u64, n: u64) -> Booking {
        Booking { id: Hash64::from_u64_word(id), start, end, remaining: [n; 9] }
    }
    fn calendar(start: u64, end: u64, n: u64) -> Calendar {
        Calendar { intervals: vec![(start, end, [n; 9])], total: [n; 9], direct: [1; 9] }
    }
    #[test]
    fn arriving_calendar_cannot_relax_an_earlier_close_or_omit_another_pending_slot() {
        let mut old = Active::default();
        old.add(calendar(5, 15, 10), vec![booking(1, 6, 14, 4)]).unwrap();
        let next = calendar(12, 50, 100);
        let batch = [booking(2, 12, 20, 3)];
        let mut new = booking(3, 15, 35, 2);
        old.incoming(&batch, &next, std::slice::from_ref(&new)).unwrap();
        for axis in 0..9 {
            new.remaining[axis] += 1;
            assert!(old.incoming(&batch, &next, std::slice::from_ref(&new)).is_err());
            new.remaining[axis] -= 1;
        }
        new.start = 16;
        new.remaining = [50; 9];
        old.incoming(&batch, &next, &[new]).unwrap();
        assert!(old.incoming(&[], &next, &[booking(1, 16, 17, 1)]).is_err());
    }
    #[test]
    fn projection_compares_the_whole_original_before_clipping_and_rechecks_restored_totals() {
        let a = booking(1, 0, 17, 3);
        let mut short = a.clone();
        short.end = 16;
        let limits = calendar(7, 15, 4);
        limits.check_overlap([&a, &a]).unwrap();
        assert!(limits.check_overlap([&a, &short]).is_err());
        let mut active = Active::default();
        active.add(limits, vec![booking(2, 7, 15, 3)]).unwrap();
        active.add(calendar(0, 20, 10), vec![a]).unwrap();
        assert!(active.check(&[]).is_err());
    }
}
