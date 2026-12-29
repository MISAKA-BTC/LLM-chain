//! A restored suffix is checked in the forward orientation, even just
//! before undo. Only the actual native cursor proves a boundary crossing.
use super::*;
use crate::palw_state_v2::exec_carrier;

pub(super) fn previous(entries: &[Entry], point: &Point, now: Observed) -> io::Result<Observed> {
    let mut pairs = entries.iter().filter_map(|entry| match entry {
        Entry::LastPoint { old, new } => Some((old.as_ref(), new.as_ref())),
        _ => None,
    });
    let Some((Some(parent), Some(child))) = pairs.next() else { return Err(invalid()) };
    let mut clocks = entries.iter().filter_map(|entry| match entry {
        Entry::KernelRouteRow { table: TABLE, key, old, new } if key.as_slice() == exec_carrier::CURSOR => {
            Some((old.as_deref(), new.as_deref()))
        }
        _ => None,
    });
    let Some((Some(old), Some(new))) = clocks.next() else { return Err(invalid()) };
    let previous = Observed {
        block: parent.block,
        daa: parent.daa_score,
        ms: exec_carrier::cursor_clock_for_block(old, parent.block)?.ok_or_else(invalid)?,
    };
    if pairs.next().is_some()
        || clocks.next().is_some()
        || child != point
        || (child.block, child.daa_score) != (now.block, now.daa)
        || child.block == parent.block
        || parent.block == Hash64::default()
        || !now.follows(previous)
        || exec_carrier::cursor_clock_for_block(new, child.block)? != Some(now.ms)
    {
        return Err(invalid());
    }
    Ok(previous)
}

/// Check the actual two selected clocks, not just which side of the
/// deadline they fall on. Multiple parents can share a legal window.
pub(super) fn verify_failure_edge(
    entries: &[Entry], point: &Point, now: Observed, published_clock: u64, terminal_clock: u64,
) -> io::Result<()> {
    if now.ms != terminal_clock || previous(entries, point, now)?.ms != published_clock {
        return Err(invalid());
    }
    Ok(())
}

impl Selected {
    /// Reject a stale parent *before* advancing. In particular a second
    /// block at the same ms cannot stand in for the first missed cut.
    pub(super) fn checked_through(&self, tip: Observed, bounds: court::Limits) -> io::Result<()> {
        self.checked_publication(tip, bounds, false)
    }
    pub(super) fn keep_publication(&mut self, before: Option<Self>, published: bool) -> io::Result<()> {
        if published {
            if before.is_some_and(|old| old.missed.is_some()) || self.certificate.is_none() {
                return Err(invalid());
            }
            self.missed = None;
        }
        Ok(())
    }
    pub(super) fn checked_publication(&self, tip: Observed, bounds: court::Limits, published: bool) -> io::Result<()> {
        let positions = [
            Some(self.original),
            self.g14.map(|p| p.0),
            self.certificate.map(|p| p.0),
            self.adverse.map(|p| p.0),
            self.missed.map(|p| p.0),
            self.locked,
        ];
        for (index, point) in positions.iter().enumerate() {
            let Some(point) = point else { continue };
            if !tip.follows(*point)
                || !point.follows(self.original)
                || positions[..index].iter().flatten().any(|p| p.block == point.block && p != point)
            {
                return Err(invalid());
            }
        }
        if (tip.ms > bounds.publication_ms && !published) != self.missed.is_some()
            || published && self.certificate.is_none()
            || (tip.ms >= bounds.lock_ms) != self.locked.is_some()
            || self.missed.is_some_and(|(p, _)| p.ms <= bounds.publication_ms || p.ms >= bounds.lock_ms && self.locked != Some(p))
            || self.locked.is_some_and(|p| p.ms < bounds.lock_ms || !published && self.missed.is_none_or(|(m, _)| !p.follows(m)))
        {
            return Err(invalid());
        }
        Ok(())
    }
}
