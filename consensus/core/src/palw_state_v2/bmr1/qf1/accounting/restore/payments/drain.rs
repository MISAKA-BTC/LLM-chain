//! Selected, retained journal only. The replay engine checks the original
//! parent prefix on both attach and detach. Tie its physical deletions to
//! the exact funded reporter tranches before checking the coinbase body.
//! A DAA alone cannot identify which of two successive blocks paid.
use super::*;
use crate::{
    palw_bond_budget_v1::{PALW_BUDGET_TABLE_CLAIMS_V1 as CLAIMS, PalwBudgetClaimRowV1 as Row},
    palw_state_v2::{PalwDeltaEntryV2 as Entry, PalwPayoutV2 as Payout},
};

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Kind {
    Cash,
    Receipt,
    Once,
}
type Index<'a> = (Kind, &'a [u8], usize);

fn location((i, entry): (usize, &Entry)) -> Option<Index<'_>> {
    match entry {
        Entry::Payout { key, .. } => Some((Kind::Cash, key.as_byte_slice(), i)),
        Entry::BondBudgetRow { table: CLAIMS, key, .. } => Some((Kind::Receipt, key, i)),
        Entry::KernelRouteRow { table: ONCE, key, .. } => Some((Kind::Once, key, i)),
        _ => None,
    }
}

fn writes<'a, 'b>(index: &'a [Index<'b>], kind: Kind, key: &[u8]) -> &'a [Index<'b>] {
    let start = index.partition_point(|&(k, id, _)| (k, id) < (kind, key));
    let rest = &index[start..];
    &rest[..rest.partition_point(|&(k, id, _)| k == kind && id == key)]
}

fn change(entry: &Entry, old: Option<Row>, new: Option<Row>) -> bool {
    let Entry::BondBudgetRow { table: CLAIMS, old: from, new: to, .. } = entry else { return false };
    let decode = |bytes: &Option<Vec<u8>>| bytes.as_deref().map(borsh::from_slice::<Row>).transpose().ok();
    decode(from) == Some(old) && decode(to) == Some(new)
}

struct Edge<'a> {
    entries: &'a [Entry],
    index: &'a [Index<'a>],
    now: u64,
    window: u64,
}

impl Edge<'_> {
    fn check(&self, state: &PalwChainStateV2, marker: Marker) -> Checked<()> {
        let o = marker.obligation;
        let award = Hash64::from_bytes(o.subject);
        let queue = reporter_tranche_queue_v1(award, o.ordinal);
        let book = state.bond_budget.as_ref().ok_or(RIGHT)?;
        let debt = book.claims.get(&award).ok_or(RIGHT)?;
        let income = native_queued_income_id_v1(queue, &debt.bond);
        let cash = writes(self.index, Kind::Cash, queue.as_byte_slice());
        let claims = writes(self.index, Kind::Receipt, income.as_byte_slice());
        let once = writes(self.index, Kind::Once, &o.id_v1());
        if cash.is_empty() && claims.is_empty() && once.is_empty() {
            return Ok(());
        }
        let binding = book.reporter_income.get(&award).ok_or(RIGHT)?;
        let amount = marker.amount;
        if marker.consumer != Consumer::BondBudgetTick
            || marker.debit != (Debit::Held { amount })
            || amount == 0
            || o.party != [0; 64]
            || debt.origin != PalwBudgetOriginV1::DeferredReporterIncome
            || binding.recipient != Some(debt.bond)
            || binding.maximum != debt.reserved.reward_sompi
            || binding.awarded_daa != Some(debt.accepted_daa)
            || o.ordinal.checked_add(amount).is_none_or(|end| end > debt.consumed.reward_sompi)
            || !(debt.accepted_daa..=self.now).contains(&marker.settled_daa)
        {
            return Err(RIGHT);
        }
        let payout = Payout { payload: binding.payload, amount };
        let vector = PalwBudgetVectorV1 { reward_sompi: amount, ..PalwBudgetVectorV1::ZERO };
        let opened = Row {
            bond: debt.bond,
            model: None,
            accepted_daa: marker.settled_daa,
            reuse_not_before: marker.settled_daa.checked_add(self.window).ok_or(RIGHT)?,
            reserved: vector,
            consumed: vector,
            open: false,
            live: true,
            in_window: true,
            origin: PalwBudgetOriginV1::NativeIncomeQueued,
            liability_sompi: 0,
        };
        let receipt = book.claims.get(&income);
        let pending = state.pending_payout(&queue);
        if !once.is_empty() {
            // Creation consumes progress, then opens the hold, stamps
            // the once row and credits the queue. This block cannot drain it.
            let ([(_, _, put)], [(_, _, seal)], [(_, _, credit)]) = (claims, once, cash) else { return Err(RIGHT) };
            let previous = Row { consumed: PalwBudgetVectorV1 { reward_sompi: o.ordinal, ..PalwBudgetVectorV1::ZERO }, ..*debt };
            let progress = &self.entries[put.checked_sub(1).ok_or(RIGHT)?];
            if marker.settled_daa != self.now
                || o.ordinal.checked_add(amount) != Some(debt.consumed.reward_sompi)
                || !matches!(progress, Entry::BondBudgetRow { table: CLAIMS, key, .. } if key.as_slice() == award.as_byte_slice())
                || !change(progress, Some(previous), Some(*debt))
                || !(put < seal && seal < credit)
                || receipt != Some(&opened)
                || pending != Some(&payout)
                || !change(&self.entries[*put], None, Some(opened))
                || !matches!(&self.entries[*seal], Entry::KernelRouteRow { old: None, new: Some(bytes), .. }
                    if borsh::from_slice::<Marker>(bytes).ok() == Some(marker))
                || !matches!(&self.entries[*credit], Entry::Payout { old: None, new: Some(p), .. } if *p == payout)
            {
                return Err(RIGHT);
            }
            return Ok(());
        }
        if pending.is_some() {
            return Err(RIGHT);
        }
        if cash.is_empty() {
            // Only expiration may remove a previously paid receipt.
            let [(_, _, i)] = claims else { return Err(RIGHT) };
            let Entry::BondBudgetRow { old: Some(bytes), new: None, .. } = &self.entries[*i] else { return Err(RIGHT) };
            let row: Row = borsh::from_slice(bytes).map_err(|_| RIGHT)?;
            if receipt.is_some()
                || row.reuse_not_before > self.now
                || row.reuse_not_before < opened.reuse_not_before
                || row != (Row { live: false, reuse_not_before: row.reuse_not_before, ..opened })
            {
                return Err(RIGHT);
            }
            return Ok(());
        }
        let [(_, _, paid)] = cash else { return Err(RIGHT) };
        let extended = Row { reuse_not_before: self.now.checked_add(self.window).ok_or(RIGHT)?, ..opened };
        let closed = Row { live: false, ..extended };
        if receipt != Some(&closed) || !matches!(&self.entries[*paid], Entry::Payout { old: Some(p), new: None, .. } if *p == payout) {
            return Err(RIGHT);
        }
        // A later block at the same DAA omits the no-op deadline write.
        let (first, last) = match claims {
            [(_, _, i)] if extended == opened => (*i, *i),
            [(_, _, i), (_, _, j)] if extended != opened && change(&self.entries[*i], Some(opened), Some(extended)) => (*i, *j),
            _ => return Err(RIGHT),
        };
        if *paid >= first || !change(&self.entries[last], Some(extended), Some(closed)) {
            return Err(RIGHT);
        }
        Ok(())
    }
}

impl PalwChainStateV2 {
    /// Only for an authenticated post-state and its own retained delta.
    /// No old marker is required below the original settlement fence.
    pub fn check_restored_reporter_drain_v1(&self, params: &PalwStateParamsV2, entries: &[Entry]) -> Result<(), PalwStateV2Error> {
        let now = self.last_point().ok_or(RIGHT)?.daa_score;
        if !params.reporter_income_active_at(now) || !params.settlement_once_active_at(now) {
            return Ok(());
        }
        // A replaced or removed marker would be invisible to the
        // post-state walk, especially for awards spanning the fence.
        for entry in entries {
            if let Entry::KernelRouteRow { table: ONCE, key, old, new } = entry {
                if let Some(bytes) = old {
                    let previous: Marker = borsh::from_slice(bytes).map_err(|_| RIGHT)?;
                    if previous.obligation.leg == Leg::ReporterAwardTranche {
                        return Err(RIGHT);
                    }
                }
                let Some(bytes) = new.as_deref() else { continue };
                let m: Marker = borsh::from_slice(bytes).map_err(|_| RIGHT)?;
                if m.obligation.leg == Leg::ReporterAwardTranche {
                    m.validate_v1(key).map_err(|_| RIGHT)?;
                    if self.kernel_route.as_ref().and_then(|route| route.aux.get(&(ONCE, m.obligation.id_v1().to_vec())))
                        != new.as_ref()
                    {
                        return Err(RIGHT);
                    }
                }
            }
        }
        let locations = entries.iter().enumerate().filter_map(location);
        let count = locations.clone().count();
        if count == 0 {
            return Ok(());
        }
        let memory = |e: std::io::Error| {
            PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<usize>("restored reporter drain index", &e.to_string()))
        };
        let mut index = Scratch::new(count).map_err(memory)?;
        for item in locations {
            index.push(item).map_err(memory)?;
        }
        let edge = Edge { entries, index: index.sorted(), now, window: params.bond_budget().ok_or(RIGHT)?.policy.window_daa };
        for marker in marker_rows(self) {
            let marker = marker?;
            if marker.obligation.leg == Leg::ReporterAwardTranche {
                if !params.settlement_once_active_at(marker.settled_daa) {
                    return Err(RIGHT);
                }
                edge.check(self, marker)?;
            }
        }
        Ok(())
    }
}
