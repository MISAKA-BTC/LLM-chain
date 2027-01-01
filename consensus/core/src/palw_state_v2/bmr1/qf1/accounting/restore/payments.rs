//! The original reporter-income and settlement-once fences are independent.
//! Never require a marker for a pre-fence tranche. After activation every
//! increment starts at the preceding total and has a distinct payment key.
use super::*;
mod drain;
use crate::palw_bond_budget_v1::PalwBudgetVectorV1;
use crate::palw_settlement_once_v1::{
    PALW_SETTLEMENT_ONCE_TABLE_V1 as ONCE, PalwSettlementConsumerV1 as Consumer, PalwSettlementDebitV1 as Debit,
    PalwSettlementLegV1 as Leg, PalwSettlementObligationV1 as Obligation, PalwSettlementOnceRowV1 as Marker,
};
use crate::palw_state_v2::palw_bond_budget_fold_v1::{native_queued_income_id_v1, reporter_tranche_queue_v1};

type Tranche = (Hash64, u64, u64, u64);

fn marker_rows(state: &PalwChainStateV2) -> impl Iterator<Item = Checked<Marker>> + '_ {
    state.kernel_route.iter().flat_map(|route| {
        route.aux.range((ONCE, Vec::new())..).take_while(|((table, _), _)| *table == ONCE).map(|((_, key), bytes)| {
            let m: Marker = borsh::from_slice(bytes).map_err(|_| RIGHT)?;
            m.validate_v1(key).map_err(|_| RIGHT)?;
            Ok(m)
        })
    })
}

fn marker_memory(e: std::io::Error) -> PalwStateV2Error {
    PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Tranche>("restored reporter tranche progress", &e.to_string()))
}

impl PalwChainStateV2 {
    pub fn check_restored_reporter_payments_v1(&self, params: &PalwStateParamsV2) -> Result<(), PalwStateV2Error> {
        let Some(point) = self.last_point() else { return Ok(()) };
        let now = point.daa_score;
        // Every opener (including split filings and named verdicts) uses
        // the offence acceptance DAA, never today's tip or disclosure time.
        for (id, pending) in &self.reward_pending {
            let conviction = self.consumed_offence(id).ok_or(RIGHT)?;
            if conviction.accepted_daa.checked_add(params.window_receipt()) != Some(pending.reveal_until) || pending.reveal_until < now
            {
                return Err(RIGHT);
            }
        }
        // Individual CCU convictions always enter the ordinary reveal
        // sweep. They cannot use another contract's immediate priority
        // payment or forfeit at the inclusive last disclosure point.
        if let Some(route) = &self.kernel_route {
            for entry in records(route, row(COLLECTION, &[])) {
                let (offence, raw) = entry?;
                let conviction = self.consumed_offence(&offence).ok_or(RIGHT)?;
                if conviction.kind != PalwOffenceKindV1::CourtConviction {
                    continue;
                }
                let receipt: RecoveryReceipt = borsh::from_slice(raw).map_err(|_| RIGHT)?;
                if receipt.finder_reserve == 0 {
                    continue;
                }
                let end = conviction.accepted_daa.checked_add(params.window_receipt()).ok_or(RIGHT)?;
                let award = native_reporter_binding_id_v1(offence);
                let paid_at = self.bond_budget.as_ref().and_then(|book| book.reporter_income.get(&award)).and_then(|b| b.awarded_daa);
                if receipt.remaining_reserve() != Some(if now <= end { receipt.finder_reserve } else { 0 })
                    || self.reward_pending(&offence).is_some() != (now <= end)
                    || paid_at.is_some_and(|at| at <= end)
                {
                    return Err(RIGHT);
                }
            }
        }
        // A migrated old award can have a binding and legacy cash together.
        // Only post-fence awards require the permanent funded debt row.
        if params.reporter_income_active_at(now) {
            let book = self.bond_budget.as_ref().ok_or(RIGHT)?;
            if book.header.version < crate::palw_bond_budget_v1::PALW_BOND_BUDGET_STATE_VERSION_V2 {
                return Err(RIGHT);
            }
            for (award, binding) in &book.reporter_income {
                if binding.awarded_daa.is_some() && params.reporter_income_active_at(binding.accepted_daa) {
                    // The original collection already debited its collateral.
                    // Staging the award never creates another bond liability.
                    let debt = book.claims.get(award).ok_or(RIGHT)?;
                    if debt.origin != PalwBudgetOriginV1::DeferredReporterIncome || debt.liability_sompi != 0 {
                        return Err(RIGHT);
                    }
                }
            }
            for &id in self.consumed_offences.keys() {
                let award = native_reporter_binding_id_v1(id);
                let Some(winner) = book.reporter_income.get(&award) else { continue };
                let Some(at) = winner.awarded_daa else { continue };
                if params.settlement_once_active_at(at) {
                    let key = Obligation::of(Leg::ReporterAward, id.as_bytes()).id_v1().to_vec();
                    if !self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(ONCE, key))) {
                        return Err(RIGHT);
                    }
                }
            }
        }
        if !params.settlement_once_active_at(now) {
            return Ok(());
        }
        let mut count = 0usize;
        let mut awarded = 0u128;
        for row in marker_rows(self) {
            let m = row?;
            let o = m.obligation;
            if !matches!(o.leg, Leg::ReporterAward | Leg::ReporterAwardTranche) {
                continue;
            }
            if m.amount == 0
                || m.debit != (Debit::Held { amount: m.amount })
                || o.party != [0; 64]
                || m.settled_daa > now
                || !params.settlement_once_active_at(m.settled_daa)
            {
                return Err(RIGHT);
            }
            if o.leg == Leg::ReporterAwardTranche {
                if m.consumer != Consumer::BondBudgetTick {
                    return Err(RIGHT);
                }
                count = count.checked_add(1).ok_or(RIGHT)?;
                continue;
            }
            let id = Hash64::from_bytes(o.subject);
            let r = self.consumed_offence(&id).ok_or(RIGHT)?;
            let cash = self.reporter_reward(&id).or_else(|| self.pending_payout(&palw_reporter_payout_key_v1(&id)));
            let winner = self.bond_budget.as_ref().and_then(|b| b.reporter_income.get(&native_reporter_binding_id_v1(id)));
            if m.consumer != Consumer::ReporterReveal
                || o.ordinal != 0
                || r.accepted_daa > m.settled_daa
                || m.amount > r.collected
                || r.kind == PalwOffenceKindV1::CourtConviction
                    && self.qf1_bmr1_recovery(id).is_some()
                    && r.accepted_daa.checked_add(params.window_receipt()).is_none_or(|end| m.settled_daa <= end)
                || self.qf1_bmr1_recovery(id).is_some_and(|receipt| receipt.awarded != m.amount)
                || producer_award::settled_amount(self, id)?.is_some_and(|amount| amount != m.amount)
                || self.reward_pending(&id).is_some()
                || cash.is_some_and(|p| p.amount != m.amount)
                || (params.reporter_income_active_at(m.settled_daa) && winner.is_none())
                || winner.is_some_and(|w| w.awarded_daa != Some(m.settled_daa) || w.maximum != m.amount)
            {
                return Err(RIGHT);
            }
            awarded = awarded.checked_add(u128::from(m.amount)).ok_or(RIGHT)?;
        }
        if awarded > self.reporter_counters.awarded_sompi {
            return Err(RIGHT);
        }
        let Some(book) = self.bond_budget.as_ref() else { return if count == 0 { Ok(()) } else { Err(RIGHT) } };
        let mut parts = Scratch::<Tranche>::new(count).map_err(marker_memory)?;
        if count > 0 {
            for marker in marker_rows(self) {
                let m = marker?;
                if m.obligation.leg == Leg::ReporterAwardTranche {
                    parts
                        .push((Hash64::from_bytes(m.obligation.subject), m.obligation.ordinal, m.amount, m.settled_daa))
                        .map_err(marker_memory)?;
                }
            }
        }
        let mut progress = parts.sorted().iter().peekable();
        for (&award, debt) in &book.claims {
            if debt.origin != PalwBudgetOriginV1::DeferredReporterIncome {
                continue;
            }
            let binding = book.reporter_income.get(&award).ok_or(RIGHT)?;
            let mut next = params.settlement_once_active_at(debt.accepted_daa).then_some(0);
            let mut previous = debt.accepted_daa;
            while let Some(&(_, start, amount, daa)) = progress.next_if(|part| part.0 == award) {
                if next.is_some_and(|p| p != start) || daa < previous {
                    return Err(RIGHT);
                }
                previous = daa;
                next = Some(start.checked_add(amount).ok_or(RIGHT)?);
                let queue = reporter_tranche_queue_v1(award, start);
                let receipt = book.claims.get(&native_queued_income_id_v1(queue, &debt.bond));
                let payout = self.pending_payout(&queue);
                // After payment the receipt remains non-live for W, then
                // expires. Its disappearance alone never proves payment.
                let window = params.bond_budget().ok_or(RIGHT)?.policy.window_daa;
                let earliest_release = daa.checked_add(window).ok_or(RIGHT)?;
                if receipt.is_none() && now < earliest_release
                    || payout.is_some() != receipt.is_some_and(|r| r.live)
                    || payout.is_some_and(|p| p.amount != amount || p.payload != binding.payload)
                    || receipt.is_some_and(|r| {
                        // This queue is unique to (award, progress). The
                        // writer starts W at enqueue and only an actual
                        // drain can advance it. A retained receipt bounds
                        // the payment clock without proving a coinbase.
                        let clock = r.reuse_not_before.checked_sub(window);
                        let valid_clock =
                            if r.live { clock == Some(daa) } else { clock.is_some_and(|paid| (daa..=now).contains(&paid)) };
                        r.origin != PalwBudgetOriginV1::NativeIncomeQueued
                            || r.bond != debt.bond
                            || !r.in_window
                            || r.open
                            || r.accepted_daa != daa
                            || !valid_clock
                            || r.model.is_some()
                            || r.liability_sompi != 0
                            || r.reserved != (PalwBudgetVectorV1 { reward_sompi: amount, ..PalwBudgetVectorV1::ZERO })
                            || r.consumed != r.reserved
                    })
                {
                    return Err(RIGHT);
                }
            }
            if next.is_some_and(|n| n != debt.consumed.reward_sompi) {
                return Err(RIGHT);
            }
        }
        if progress.next().is_some() {
            return Err(RIGHT);
        }
        Ok(())
    }
}
