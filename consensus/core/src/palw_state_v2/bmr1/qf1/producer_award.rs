//! RFC-0017 §7. A verdict has one native named challenger. Freeze the
//! entitlement with the conviction, even if no post-Final lot was needed.
//! An ineligible challenger never prevents debit or receives the reserve.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
type Checked<T> = Result<T, PalwStateV2Error>;

#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
pub(super) struct Payment {
    claim: Hash64,
    accused: PalwBondKeyV2,
    challenger: PalwBondKeyV2,
    collected: u64,
    reserve: u64,
    payload: Option<Hash64>,
    closed: bool,
}
wire_struct!(Payment; Hash64, PalwBondKeyV2, PalwBondKeyV2, u64, u64, Option<Hash64>, bool);

fn independent_registration(accused: &PalwBondStateV2, challenger: &PalwBondStateV2) -> bool {
    accused.operator_id != challenger.operator_id
        && accused.pubkey != challenger.pubkey
        && accused.payout_payload != challenger.payout_payload
}

impl Payment {
    fn winner(self) -> Option<PalwRewardWinnerV1> {
        self.payload.map(|payload| PalwRewardWinnerV1 {
            committed_daa: 0,
            commitment: Hash64::default(),
            reporter: self.challenger,
            payload,
        })
    }
    fn check(self, state: &PalwChainStateV2, id: Hash64) -> Checked<()> {
        let record = state.consumed_offence(&id).ok_or(INVALID)?;
        let route = state.kernel_route.as_ref().ok_or(INVALID)?;
        let (cut, accepted): (u64, u64) = route.aux_row(TABLE, &row(PRODUCER40, self.claim.as_byte_slice())).ok_or(INVALID)?;
        if accepted < cut
            || accepted > record.accepted_daa
            || palw_court_conviction_offence_id_v1(&self.accused.0, &self.claim) != id
            || record.kind != PalwOffenceKindV1::CourtConviction
            || record.accused != self.accused.0
            || record.claim_id != self.claim
            || record.collected != self.collected
            || self.collected > record.amount
            || u128::from(self.reserve) != CourtSplit::Finder40.reserve(self.collected.into())
            || self.payload.is_some()
                && (self.reserve == 0
                    || self.challenger == self.accused
                    || state.bond(&self.challenger).is_some_and(|bond| bond.registered_daa > record.accepted_daa))
            || state.qf1_bmr1_recovery(id).is_some()
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

fn key(id: Hash64) -> Vec<u8> {
    row(PRODUCER_RECOVERY, id.as_byte_slice())
}

pub(in crate::palw_state_v2) fn open_producer(
    b: &mut TransitionBuilder<'_>,
    id: Hash64,
    challenger: PalwBondKeyV2,
    extracted: u128,
) -> Checked<Option<(u64, Option<PalwRewardWinnerV1>)>> {
    let conviction = b.state.consumed_offence(&id).ok_or(INVALID)?;
    let claim = conviction.claim_id;
    let Some(route) = &b.state.kernel_route else { return Ok(None) };
    if split_for(route, PRODUCER40, claim).map_err(|_| INVALID)? == CourtSplit::Legacy49 {
        return Ok(None);
    }
    if extracted != 0 || route.aux.contains_key(&(TABLE, key(id))) {
        return Err(INVALID);
    }
    let accused = PalwBondKeyV2(conviction.accused);
    let collected = conviction.collected;
    let reserve = CourtSplit::Finder40.reserve(u128::from(collected)) as u64;
    let payload = b
        .state
        .bond(&accused)
        .zip(b.state.bond(&challenger))
        .and_then(|(a, c)| (reserve != 0 && accused != challenger && independent_registration(a, c)).then_some(c.payout_payload));
    let payment = Payment { claim, accused, challenger, collected, reserve, payload, closed: reserve == 0 };
    payment.check(&b.state, id)?;
    if let Some(debit) = b.state.bmr1_court_collection(id) {
        if !same_source(payment, &debit) {
            return Err(INVALID);
        }
    }
    b.write_kernel_row_encoded_v1(TABLE, &key(id), Some(&payment))?;
    update_totals(b, |s| {
        s.recovered = s.recovered.checked_add(collected.into())?;
        s.finder_reserved = s.finder_reserved.checked_add(reserve.into())?;
        s.court_burn = s.court_burn.checked_add((collected - reserve).into())?;
        Some(())
    })?;
    Ok(Some((reserve, payment.winner())))
}

fn same_source(p: Payment, c: &crate::palw_bmr1::CourtCollection) -> bool {
    p.claim == c.claim
        && p.accused == c.funding
        && p.collected == c.offence.collected
        && p.reserve == c.finder_allocation
        && crate::palw_native_settlement_v1::conditional::available(p.collected, 0, c.initial_burn, p.reserve) == Some(0)
}

pub(super) fn matches_debit(state: &PalwChainStateV2, id: Hash64, c: &crate::palw_bmr1::CourtCollection) -> bool {
    state.kernel_route.as_ref().and_then(|r| r.aux_row::<Payment>(TABLE, &key(id))).is_some_and(|p| same_source(p, c))
}

pub(super) fn finish(b: &mut TransitionBuilder<'_>, id: Hash64, amount: u64, payee: Option<Hash64>) -> Checked<()> {
    let Some(mut p) = read::<Payment>(&b.state, key(id))? else { return Ok(()) };
    p.check(&b.state, id)?;
    if p.closed || amount == 0 || amount != p.reserve || p.payload != payee || b.state.reward_pending(&id).is_some() {
        return Err(INVALID);
    }
    p.closed = true;
    b.write_kernel_row_encoded_v1(TABLE, &key(id), Some(&p))?;
    update_totals(b, |s| {
        s.finder_reserved = s.finder_reserved.checked_sub(amount.into())?;
        if payee.is_some() {
            s.finder_awarded = s.finder_awarded.checked_add(amount.into())?;
        } else {
            s.court_burn = s.court_burn.checked_add(amount.into())?;
        }
        Some(())
    })
}

// A drained queue no longer carries the amount, but the retained
// decision still fixes it, including a permanently forgone award.
pub(super) fn settled_amount(state: &PalwChainStateV2, id: Hash64) -> Checked<Option<u64>> {
    let Some(payment) = read::<Payment>(state, key(id))? else { return Ok(None) };
    Ok(Some(if payment.closed && payment.payload.is_some() { payment.reserve } else { 0 }))
}

pub(super) fn audit(state: &PalwChainStateV2, route: &PalwKernelRouteStateV1) -> Checked<SupplyTotals> {
    let mut sums = SupplyTotals::default();
    for entry in accounting::records(route, row(PRODUCER_RECOVERY, &[])) {
        let (id, raw) = entry?;
        let p: Payment = borsh::from_slice(raw).map_err(|_| INVALID)?;
        p.check(state, id)?;
        // The verdict froze eligibility. Check surviving registrations
        // without requiring a historical bond to remain present or active.
        if let Some(payload) = p.payload
            && let Some(challenger) = state.bond(&p.challenger)
            && (challenger.payout_payload != payload
                || state.bond(&p.accused).is_some_and(|accused| !independent_registration(accused, challenger)))
        {
            return Err(INVALID);
        }
        match (state.reward_pending(&id), p.closed) {
            (Some(pending), false)
                if p.reserve != 0
                    && pending.amount == p.reserve
                    && pending.evidence_id == Hash64::default()
                    && pending.best == p.winner() => {}
            (None, true) => {}
            _ => return Err(INVALID),
        }
        let paid = if p.closed && p.payload.is_some() { p.reserve } else { 0 };
        accounting::check_disbursement(state, id, paid, p.payload, Some(p.challenger))?;
        let held = if p.closed { 0 } else { p.reserve };
        let burned = crate::palw_native_settlement_v1::conditional::available(p.collected, paid, 0, held).ok_or(INVALID)?;
        sums.recovered = sums.recovered.checked_add(p.collected.into()).ok_or(INVALID)?;
        sums.finder_reserved = sums.finder_reserved.checked_add(held.into()).ok_or(INVALID)?;
        sums.finder_awarded = sums.finder_awarded.checked_add(paid.into()).ok_or(INVALID)?;
        sums.court_burn = sums.court_burn.checked_add(burned.into()).ok_or(INVALID)?;
    }
    // Check the reverse direction too, including a deleted payment together
    // with deleted totals. Minimal-work convictions have different IDs.
    if accounting::records(route, row(PRODUCER40, &[])).next().is_some() {
        for (&id, c) in &state.consumed_offences {
            if c.kind == PalwOffenceKindV1::CourtConviction
                && palw_court_conviction_offence_id_v1(&c.accused, &c.claim_id) == id
                && route.aux.contains_key(&(TABLE, row(PRODUCER40, c.claim_id.as_byte_slice())))
                && !route.aux.contains_key(&(TABLE, key(id)))
            {
                return Err(INVALID);
            }
        }
    }
    Ok(sums)
}

#[cfg(test)]
mod tests;
