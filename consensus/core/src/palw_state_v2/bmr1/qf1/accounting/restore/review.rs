//! Retirement freezes the opening set. Later Court debits may shrink it.
//! Recompute each retained balance from the indexed residual lots, using
//! the original opening capacity and the price of each still-live escrow.
use super::*;
use crate::palw_tb1::mad2_admission::review::Record;
use crate::tx::TransactionOutpoint;

#[derive(Default)]
pub(super) struct Reviews {
    schedules: usize,
    balances: usize,
    expected_schedules: usize,
    expected_balances: usize,
}

impl Reviews {
    pub(super) fn observe(&mut self, state: &PalwChainStateV2, route: &PalwKernelRouteStateV1, key: &[u8], raw: &[u8]) -> Checked<()> {
        match (key.first(), key.len()) {
            (Some(b'G'), 73) => self.schedules = self.schedules.checked_add(1).ok_or(LOT)?,
            (Some(b'H'), 141) => self.balances = self.balances.checked_add(1).ok_or(LOT)?,
            (Some(b'Y'), 65) => {
                let record: Record = borsh::from_slice(raw).map_err(|_| LOT)?;
                let model = record.terms.model;
                if model.as_byte_slice() != &key[1..] {
                    return Err(LOT);
                }
                let now = state.last_point().ok_or(LOT)?.daa_score;
                if record.active(now) && state.bmr1_retirement(model).is_none() {
                    self.active(state, route, record)?;
                }
            }
            _ => (),
        }
        Ok(())
    }

    fn active(&mut self, state: &PalwChainStateV2, route: &PalwKernelRouteStateV1, record: Record) -> Checked<()> {
        let model = record.terms.model;
        let case = record.terms.case_id;
        let opening = state.bmr1_opening_assets(case).ok_or(LOT)?;
        let units = opening.lots.count.checked_add(1).ok_or(LOT)?;
        if opening.review != record
            || state.moe3_market(model) != Some(opening.market)
            || state.class(&model).map(|row| row.artifact_root) != Some(record.terms.artifact)
            || units > review_limit(state, case)?
            || read::<u32>(state, review_hold::scheduled(record.terms.deadline, model))? != Some(units)
        {
            return Err(LOT);
        }
        self.expected_schedules = self.expected_schedules.checked_add(1).ok_or(LOT)?;
        let min = PalwBondKeyV2(TransactionOutpoint::new(Hash64::default(), 0));
        let max = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_bytes([255; 64]), u32::MAX));
        let mut rows = route.retirement_lots.range((model, min, 0)..=(model, max, u64::MAX)).peekable();
        let mut count = 0u32;
        let mut registrant = 0u128;
        let mut mining = 0u128;
        while let Some(&&(_, bond, _)) = rows.peek() {
            self.expected_balances = self.expected_balances.checked_add(1).ok_or(LOT)?;
            let mut total = 0u64;
            let mut detached = 0u64;
            while let Some(&(_, _, index)) = rows.next_if(|entry| entry.1 == bond) {
                count = count.checked_add(1).ok_or(LOT)?;
                let lot = state.bmr1_lot_checked_v1(bond, index)?.ok_or(LOT)?;
                let bucket = match lot.purpose {
                    Purpose::Mining => &mut mining,
                    Purpose::Registrant => &mut registrant,
                    _ => return Err(LOT),
                };
                *bucket = bucket.checked_add(u128::from(lot.remaining)).ok_or(LOT)?;
                total = total.checked_add(lot.remaining).ok_or(LOT)?;
                let needed = if !lot.held {
                    0
                } else if let Some(id) = read::<Hash64>(state, formula::owner(bond, index))? {
                    formula::restored_price(state, lot, id)?
                } else {
                    lot.remaining
                };
                detached = detached.checked_add(lot.remaining.checked_sub(needed).ok_or(LOT)?).ok_or(LOT)?;
            }
            if read::<(u64, u64)>(state, review_hold::balance_key(bond, record))? != Some((total, detached)) {
                return Err(LOT);
            }
        }
        if count > opening.lots.count || mining > opening.lots.mining_sompi || registrant > opening.lots.registrant_sompi {
            return Err(LOT);
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Checked<()> {
        if self.schedules != self.expected_schedules || self.balances != self.expected_balances {
            return Err(LOT);
        }
        Ok(())
    }
}
