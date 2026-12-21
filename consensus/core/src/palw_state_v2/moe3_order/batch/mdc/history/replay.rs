//! Recheck mixed windows on import, including old payments between fresh
//! awards. An exhausted window or supply limit can be invisible at the tip.
use super::*;

#[derive(Default)]
struct Change {
    paid: u64,
    retired: u64,
    forfeited: u64,
}

// At most two breakpoints per outstanding predecessor debt. The two
// immutable suffix indexes already contain all earlier window transitions.
pub(in crate::palw_state_v2::moe3_order::batch::mdc) struct Replay<'a> {
    book: &'a Book,
    changes: BTreeMap<u64, Change>,
    used_supply: u64,
    recent_paid: u64,
}

impl<'a> Replay<'a> {
    pub(super) fn new(book: &'a Book, r: &PalwKernelRouteStateV1) -> Checked<Self> {
        let mut changes = BTreeMap::<u64, Change>::new();
        for (id, prior) in &book.prior {
            let PriorStatus::Pending { deadline_ms } = prior.status else { return Err(BAD) };
            let until = deadline_ms.checked_sub(book.opening.cut_ms).ok_or(BAD)?;
            if let Some(raw) = r.aux.get(&(TABLE, index(PAID, *id))) {
                let (at, _, _): Paid = borsh::from_slice(raw).map_err(|_| BAD)?;
                if at > until {
                    return Err(BAD);
                }
                let add = changes.entry(at).or_default();
                add.paid = add.paid.checked_add(prior.amount).ok_or(BAD)?;
                if let Some(end) = at.checked_add(WINDOW) {
                    let remove = changes.entry(end).or_default();
                    remove.retired = remove.retired.checked_add(prior.amount).ok_or(BAD)?;
                }
            } else if let Some(end) = until.checked_add(1) {
                let remove = changes.entry(end).or_default();
                remove.forfeited = remove.forfeited.checked_add(prior.amount).ok_or(BAD)?;
            }
        }
        let used_supply = book.opening.issued_total.checked_add(book.opening.outstanding).ok_or(BAD)?;
        Ok(Self { book, changes, used_supply, recent_paid: 0 })
    }

    pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn check(&self, ms: u64, fresh: u64, recent: u64) -> Checked<()> {
        let prior = self.book.reserved.at(ms).max(self.book.issued.at(ms).checked_add(self.recent_paid).ok_or(BAD)?);
        if self.used_supply.checked_add(fresh).is_none_or(|n| n > self.book.trial.supply_limit)
            || prior.checked_add(recent).is_none_or(|n| n > BASE_30_DAYS * 5)
        {
            return Err(BAD);
        }
        Ok(())
    }

    // The caller's second cursor retires fresh issues at the exact open left
    // endpoint. A prior payment converts reserved supply to issued supply.
    pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn advance(
        &mut self,
        ms: u64,
        fresh: u64,
        window: &mut impl FnMut(u64, u64) -> Checked<u64>,
    ) -> Checked<()> {
        while self.changes.first_key_value().is_some_and(|(&at, _)| at <= ms) {
            let (at, c) = self.changes.pop_first().ok_or(BAD)?;
            self.used_supply = self.used_supply.checked_sub(c.forfeited).ok_or(BAD)?;
            self.recent_paid = self.recent_paid.checked_sub(c.retired).and_then(|n| n.checked_add(c.paid)).ok_or(BAD)?;
            if c.paid > 0 {
                self.check(at, fresh, window(at, fresh)?)?;
            }
        }
        Ok(())
    }
}

pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn start(r: &PalwKernelRouteStateV1) -> Checked<Option<Replay<'static>>> {
    for_route(r)?.map(|book| Replay::new(book, r)).transpose()
}
