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
    starts: Vec<u64>,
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

    fn load_all(route: &Route, conflicts: impl Fn(Hash64) -> bool) -> io::Result<Self> {
        let mut active = Self::load(route)?;
        let carried = docket::carried_checked(route, Hash64::default(), Hash64::default(), &[], conflicts)?;
        for b in carried.held {
            if active.reserved.insert(b.id, b).is_some() {
                return Err(invalid());
            }
        }
        active.starts = carried.starts;
        Ok(active)
    }

    // Material turns may have no docket at all. Check the actual inputs
    // before indexing a new source and again on the restored child.
    fn with_sources(route: &Route, conflicts: impl Fn(Hash64) -> bool) -> io::Result<Self> {
        supply::check_fee_sources(route, &conflicts)?;
        Self::load_all(route, conflicts)
    }

    fn project<'a>(&'a self, calendar: &Calendar, extra: impl Iterator<Item = &'a Booking>) -> io::Result<()> {
        let rows = self.reserved.values().chain(extra);
        if self.starts.is_empty() {
            return calendar.check_overlap(rows);
        }
        calendar.check_rows(rows, true, self.starts.iter().copied())
    }

    fn check(&self, extra: &[&Booking]) -> io::Result<()> {
        for calendar in &self.calendars {
            self.project(calendar, extra.iter().copied())?;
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
        self.project(calendar, batch.clone())?;
        self.check(&batch.collect::<Vec<_>>())
    }
}

/// Unlike a repeated reference to an existing owner, a proposed First
/// must acquire its own booking. The selected writer will check the actual
/// accepting position and any other new starts in its block.
pub(super) fn check_proposed_start(route: &Route, calendar: &Calendar, booking: &Booking) -> io::Result<()> {
    Active::load_all(route, |_| false)?.incoming(&[], calendar, std::slice::from_ref(booking))
}

pub(super) fn check_live(route: &Route) -> io::Result<()> {
    // The child route already owns the new SOURCE rows on attach and
    // before undo. A new grant must not invalidate an untouched docket.
    Active::with_sources(route, |id| route.aux.contains_key(&(TABLE, key(SOURCE, id))))?.check(&[])
}

pub(super) fn check_incoming(route: &Route, pending: &[Booking], contract: &Contract) -> io::Result<()> {
    if contract.sources.iter().any(|s| route.aux.contains_key(&(TABLE, key(SOURCE, s.id)))) {
        return Err(invalid());
    }
    let proposed: BTreeSet<_> = contract.sources.iter().map(|s| s.id).collect();
    Active::with_sources(route, |id| proposed.contains(&id))?.incoming(pending, &contract.calendar, &contract.reservations)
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
    let cut = candidate.map_or_else(Hash64::default, |(_, at)| at.block);
    let other = docket::carried(route, book.times.claim, cut, &[])?;
    check_selected_upload(route, book, &other, carried, candidate)
}

pub(super) fn check_selected_upload(
    route: &Route,
    book: &court::upload::Book,
    other: &docket::Carried,
    carried: &[Booking],
    candidate: Option<(&Booking, court::Position)>,
) -> io::Result<()> {
    let mut active = Active::load(route)?;
    for b in &other.held {
        if active.reserved.insert(b.id, b.clone()).is_some() {
            return Err(invalid());
        }
    }
    if book.entries.iter().any(|(id, e)| !book.releases.contains_key(id) && active.reserved.contains_key(&e.start.booked.id)) {
        return Err(invalid());
    }
    let mut rows: Vec<_> = active.reserved.into_values().collect();
    rows.extend_from_slice(carried);
    for earlier in &active.calendars {
        book.check_capacity_with_starts(earlier, &rows, candidate, true, &other.starts)?;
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
    fn an_identical_foreign_booking_is_not_a_free_first_part() {
        let mut active = Active::default();
        let original = booking(3, 8, 9, 1);
        let room = calendar(4, 20, 12);
        active.add(room.clone(), vec![original.clone()]).unwrap();
        // Repeating the same reference is valid, acquiring it a second time isn't.
        active.check(&[&original]).unwrap();
        assert!(active.incoming(&[], &room, std::slice::from_ref(&original)).is_err());
        active.incoming(&[], &room, &[booking(4, 8, 9, 1)]).unwrap();
    }

    #[test]
    fn released_foreign_starts_remain_on_every_overlapping_calendar_without_holding_slots() {
        let mut active = Active::default();
        active.add(calendar(10, 19, 4), vec![]).unwrap();
        let next = booking(9, 15, 16, 1);
        active.starts = vec![9, 10, 10, 20];
        active.incoming(&[], &calendar(15, 16, 2), std::slice::from_ref(&next)).unwrap();
        // A newly signed calendar must account for the prior arrivals too.
        assert!(active.incoming(&[], &calendar(10, 16, 3), std::slice::from_ref(&next)).is_err());
        active.starts.push(19);
        active.check(&[]).unwrap();
        assert!(active.incoming(&[], &calendar(15, 16, 2), std::slice::from_ref(&next)).is_err());
        active.starts.push(10);
        assert!(active.check(&[]).is_err());
        active.starts.pop();
        active.check(&[]).unwrap();
    }

    #[test]
    fn restored_upload_counts_its_own_and_foreign_released_starts_once() {
        let (mut book, part) = court::upload::test_filing_prefix();
        let first = part.origin.ms;
        let cut = court::Position { block: Hash64::from_u64_word(61), ms: part.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
        book.sweep(cut, &[(part.case, BTreeSet::new())].into()).unwrap();
        let limits = calendar(first, cut.ms, 4);
        let next = booking(73, cut.ms, cut.ms, 1);
        let later = court::Position { block: Hash64::from_u64_word(62), ..cut };
        let check = |starts: &[u64], at| book.check_capacity_with_starts(&limits, &[], Some((&next, at)), true, starts);
        check(&[first - 1, first, cut.ms + 1], later).unwrap();
        assert!(check(&[first, first], later).is_err());
        assert!(check(&[], cut).is_err());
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
