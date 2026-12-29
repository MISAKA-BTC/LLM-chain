//! Recheck mixed windows on import, including old payments between fresh
//! awards. An exhausted window or supply limit can be invisible at the tip.
use super::*;

// Sweep distinct payment timestamps without materializing another copy of
// all pre-cut obligations. Expirations only reduce pressure between debits.
pub(in crate::palw_state_v2::moe3_order::batch::mdc) struct Replay<'a> {
    book: &'a Book,
    route: &'a PalwKernelRouteStateV1,
    next: Option<u64>,
}

impl<'a> Replay<'a> {
    pub(super) fn new(book: &'a Book, r: &'a PalwKernelRouteStateV1) -> Checked<Self> {
        Ok(Self { book, route: r, next: debt::next_time(r, 0)? })
    }

    pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn check(&self, ms: u64, fresh: u64, recent: u64) -> Checked<()> {
        let (due, paid, recent_paid) = self.book.deadlines.balances(self.route, ms)?;
        let cap = self.book.trial.budget().window_cap().map_err(|_| BAD)?;
        let used_supply = self.book.opening.issued_total.checked_add(paid).and_then(|n| n.checked_add(due)).ok_or(BAD)?;
        let prior = self.book.reserved.at(ms).max(self.book.issued.at(ms).checked_add(recent_paid).ok_or(BAD)?);
        if used_supply.checked_add(fresh).is_none_or(|n| n > self.book.trial.supply_limit)
            || prior.checked_add(recent).is_none_or(|n| n > cap)
        {
            return Err(BAD);
        }
        Ok(())
    }

    pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn advance(
        &mut self,
        ms: u64,
        fresh: u64,
        window: &mut impl FnMut(u64, u64) -> Checked<u64>,
    ) -> Checked<()> {
        while let Some(at) = self.next.filter(|t| *t <= ms) {
            self.check(at, fresh, window(at, fresh)?)?;
            self.next = match at.checked_add(1) {
                Some(next) => debt::next_time(self.route, next)?,
                None => None,
            };
        }
        Ok(())
    }
}

pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn start(r: &PalwKernelRouteStateV1) -> Checked<Option<Replay<'_>>> {
    for_route(r)?.map(|book| Replay::new(book, r)).transpose()
}
