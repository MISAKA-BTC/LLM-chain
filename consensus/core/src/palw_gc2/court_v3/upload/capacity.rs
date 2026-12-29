//! Reconstruct simultaneous obligations from the chosen generation history.
//! Do not turn a paid prefix into a second independent carrier reservation.
use super::*;

impl Book {
    /// Used after checking the original prefix, both when considering a
    /// first fragment and when re-reading the retained service authorization.
    /// External calendars may cover only part of the protected period.
    pub(crate) fn check_capacity(
        &self,
        calendar: &Calendar,
        carried: &[Booking],
        start: Option<(&Booking, Position)>,
        external: bool,
    ) -> io::Result<()> {
        self.check_capacity_with_starts(calendar, carried, start, external, &[])
    }

    pub(crate) fn check_capacity_with_starts(
        &self,
        calendar: &Calendar,
        carried: &[Booking],
        start: Option<(&Booking, Position)>,
        external: bool,
        other_starts: &[u64],
    ) -> io::Result<()> {
        let held = |id: &Case| self.releases.get(id).is_none_or(|r| start.is_some_and(|(_, p)| r.accepted.block == p.block));
        let active = self.entries.iter().filter(|(id, _)| held(id)).map(|(_, e)| &e.start.booked);
        if let Some((new, _)) = start
            && active.clone().chain(carried).any(|old| old.id == new.id)
        {
            return Err(invalid());
        }
        // Uploading, READY, supply failure and pending judgments all keep
        // their original signed maxima. Stored pieces are not a new demand.
        let rows = active.chain(carried).chain(start.map(|(new, _)| new));
        let closed = self.entries.iter().filter(|(id, _)| !held(id)).map(|(_, e)| e.origin.ms);
        calendar.check_rows(rows, external, closed.chain(other_starts.iter().copied()))
    }
}

/// Derived occupancy, not settlement authority. "Unused" here is the
/// number of slots without a pending case; current-block and per-second
/// admission still require the receipt, slot and original clock checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Occupancy {
    pub active: u32,
    pub unused: u32,
    pub accepted: u64,
    pub released: u64,
    pub retained_bytes: u64,
    pub fragments_left: u64,
    pub body_bytes_left: u64,
    pub pending_verification_units: u128,
    pub held_fees: u128,
}

impl Occupancy {
    pub(super) fn include(&mut self, e: &Entry, released: bool) -> io::Result<()> {
        self.accepted = self.accepted.checked_add(1).ok_or_else(invalid)?;
        self.retained_bytes = self.retained_bytes.checked_add(e.stored).ok_or_else(invalid)?;
        if released {
            self.released += 1;
            return Ok(());
        }
        self.active = self.active.checked_add(1).ok_or_else(invalid)?;
        let missing = e.start.digests.len().checked_sub(e.parts.len()).ok_or_else(invalid)?;
        self.fragments_left = self.fragments_left.checked_add(missing as u64).ok_or_else(invalid)?;
        let bytes = u64::from(e.start.bytes).checked_sub(e.stored).ok_or_else(invalid)?;
        self.body_bytes_left = self.body_bytes_left.checked_add(bytes).ok_or_else(invalid)?;
        // Terminal checking can still cover all prior parts, even on READY.
        self.pending_verification_units += u128::from(e.start.quote.verification);
        self.held_fees += u128::from(e.remaining);
        Ok(())
    }
}

impl Book {
    /// Before the selected end-of-update sweep, a different case may be
    /// overdue. It still occupies its slot and cannot prevent this case's
    /// timely response or verdict. Never use this for snapshot import.
    pub(crate) fn occupancy_before_sweep(&self) -> io::Result<Occupancy> {
        self.check_history(false)
    }

    pub fn occupancy(&self) -> io::Result<Occupancy> {
        self.check_history(true)
    }
}
